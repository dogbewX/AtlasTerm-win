//! Windows native toast notifications (WinRT `ToastNotificationManager`).
//!
//! All WinRT work runs on one dedicated MTA thread (`atlasterm-toast`) fed by an
//! mpsc channel. Failures (for example an unregistered AUMID in dev runs) return
//! [`ToastError`] and log a single warning per process; nothing here panics.

use std::sync::atomic::{AtomicBool, Ordering};

/// Callback invoked when the user clicks a toast.
pub type ActivationHandler = Box<dyn Fn() + Send + 'static>;

/// Toast delivery failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToastError {
    #[error("native toasts are not supported on this platform")]
    Unsupported,
    #[error("toast thread unavailable")]
    ThreadUnavailable,
    #[error("toast failed: {0}")]
    Failed(String),
}

static WARNED: AtomicBool = AtomicBool::new(false);

fn warn_once(err: &ToastError) {
    if !WARNED.swap(true, Ordering::Relaxed) {
        tracing::warn!("system toast unavailable: {err}");
    }
}

/// Sets the process AppUserModelID so toasts and the taskbar group under it.
#[cfg(windows)]
pub fn set_app_user_model_id(aumid: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    if let Err(err) = unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(aumid)) } {
        tracing::warn!("SetCurrentProcessExplicitAppUserModelID({aumid}) failed: {err}");
    }
}

/// No-op off Windows.
#[cfg(not(windows))]
pub fn set_app_user_model_id(_aumid: &str) {}

#[cfg(windows)]
struct ToastRequest {
    xml: String,
    on_activated: ActivationHandler,
    reply: std::sync::mpsc::SyncSender<Result<(), ToastError>>,
}

/// Sends toasts through a dedicated WinRT thread.
pub struct ToastSender {
    #[cfg(windows)]
    tx: Option<std::sync::mpsc::Sender<ToastRequest>>,
}

#[cfg(windows)]
impl ToastSender {
    /// How many shown toasts are kept alive so their `Activated` handlers can fire.
    const KEEP_ALIVE: usize = 20;

    pub fn new(aumid: &str) -> ToastSender {
        let (tx, rx) = std::sync::mpsc::channel::<ToastRequest>();
        let aumid = aumid.to_string();
        let spawned = std::thread::Builder::new()
            .name("atlasterm-toast".to_string())
            .spawn(move || toast_thread(aumid, rx));
        match spawned {
            Ok(_) => ToastSender { tx: Some(tx) },
            Err(err) => {
                tracing::warn!("failed to spawn toast thread: {err}");
                ToastSender { tx: None }
            }
        }
    }

    /// Shows a toast built from `xml`; `on_activated` runs (on a WinRT thread) when it is clicked.
    pub fn show(&self, xml: String, on_activated: ActivationHandler) -> Result<(), ToastError> {
        let result = self.send(xml, on_activated);
        if let Err(err) = &result {
            warn_once(err);
        }
        result
    }

    fn send(&self, xml: String, on_activated: ActivationHandler) -> Result<(), ToastError> {
        let tx = self.tx.as_ref().ok_or(ToastError::ThreadUnavailable)?;
        let (reply, reply_rx) = std::sync::mpsc::sync_channel(1);
        tx.send(ToastRequest { xml, on_activated, reply })
            .map_err(|_| ToastError::ThreadUnavailable)?;
        reply_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .map_err(|_| ToastError::ThreadUnavailable)?
    }
}

#[cfg(windows)]
fn toast_thread(aumid: String, rx: std::sync::mpsc::Receiver<ToastRequest>) {
    use std::collections::VecDeque;
    use windows::core::HSTRING;
    use windows::UI::Notifications::{ToastNotification, ToastNotifier};
    use windows::Win32::System::Com::{CoIncrementMTAUsage, CoInitializeEx, COINIT_MULTITHREADED};

    // windows-rs caches agile activation factories (e.g. `XmlDocument`) process-wide.
    // Pin the MTA for the process lifetime so a toast thread exiting never tears the
    // apartment down under those cached pointers (which crashed the next toast thread).
    static MTA_PINNED: std::sync::Once = std::sync::Once::new();
    MTA_PINNED.call_once(|| {
        if let Err(err) = unsafe { CoIncrementMTAUsage() } {
            tracing::warn!("CoIncrementMTAUsage failed: {err}");
        }
    });

    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if init.is_err() {
        tracing::warn!("CoInitializeEx on toast thread failed: {init:?}");
    }

    let aumid = HSTRING::from(aumid);
    let mut notifier: Option<ToastNotifier> = None;
    let mut alive: VecDeque<ToastNotification> = VecDeque::new();

    while let Ok(req) = rx.recv() {
        let result = show_one(&aumid, &mut notifier, req.xml, req.on_activated).map(|toast| {
            alive.push_back(toast);
            while alive.len() > ToastSender::KEEP_ALIVE {
                alive.pop_front();
            }
        });
        let _ = req.reply.send(result.map_err(|err| ToastError::Failed(err.to_string())));
    }

    // Release every WinRT object before leaving the apartment, then balance `CoInitializeEx`.
    drop(alive);
    drop(notifier);
    if init.is_ok() {
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
}

#[cfg(windows)]
fn show_one(
    aumid: &windows::core::HSTRING,
    notifier: &mut Option<windows::UI::Notifications::ToastNotifier>,
    xml: String,
    on_activated: ActivationHandler,
) -> windows::core::Result<windows::UI::Notifications::ToastNotification> {
    use windows::core::{IInspectable, HSTRING};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        on_activated();
        Ok(())
    }))?;
    let notifier = match notifier {
        Some(n) => n,
        None => notifier.insert(ToastNotificationManager::CreateToastNotifierWithId(aumid)?),
    };
    notifier.Show(&toast)?;
    Ok(toast)
}

#[cfg(not(windows))]
impl ToastSender {
    pub fn new(_aumid: &str) -> ToastSender {
        ToastSender {}
    }

    /// Always `Err(ToastError::Unsupported)` off Windows.
    pub fn show(&self, _xml: String, _on_activated: ActivationHandler) -> Result<(), ToastError> {
        let err = ToastError::Unsupported;
        warn_once(&err);
        Err(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_invalid_xml_returns_error_without_panicking() {
        let sender = ToastSender::new("com.atlasterm.windows.test");
        let result = sender.show("<not-xml".to_string(), Box::new(|| {}));
        assert!(result.is_err());
    }

    #[test]
    fn toast_error_display_matches_messages() {
        assert_eq!(
            ToastError::Unsupported.to_string(),
            "native toasts are not supported on this platform"
        );
        assert_eq!(ToastError::ThreadUnavailable.to_string(), "toast thread unavailable");
        assert_eq!(ToastError::Failed("x".to_string()).to_string(), "toast failed: x");
    }

    #[cfg(windows)]
    #[test]
    fn toast_invalid_xml_returns_failed_and_never_activates() {
        use std::sync::Arc;

        let sender = ToastSender::new("com.atlasterm.windows.test");
        for xml in ["<not-xml", ""] {
            let activated = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&activated);
            let result = sender.show(
                xml.to_string(),
                Box::new(move || flag.store(true, Ordering::SeqCst)),
            );
            assert!(matches!(result, Err(ToastError::Failed(_))), "{xml:?}: {result:?}");
            assert!(!activated.load(Ordering::SeqCst), "{xml:?}: activation ran");
        }
    }

    #[cfg(windows)]
    #[test]
    fn toast_sender_without_thread_returns_thread_unavailable() {
        let sender = ToastSender { tx: None };
        let result = sender.show("<not-xml".to_string(), Box::new(|| {}));
        assert_eq!(result, Err(ToastError::ThreadUnavailable));
    }

    #[cfg(windows)]
    #[test]
    fn toast_thread_survives_repeated_failures() {
        use std::time::{Duration, Instant};

        let sender = ToastSender::new("com.atlasterm.windows.test");
        for i in 0..3 {
            let started = Instant::now();
            let result = sender.show("<not-xml".to_string(), Box::new(|| {}));
            let elapsed = started.elapsed();
            assert!(matches!(result, Err(ToastError::Failed(_))), "call {i}: {result:?}");
            assert!(elapsed < Duration::from_secs(2), "call {i} took {elapsed:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn toast_failed_show_sets_warned() {
        let sender = ToastSender::new("com.atlasterm.windows.test");
        let result = sender.show("<not-xml".to_string(), Box::new(|| {}));
        assert!(result.is_err());
        assert!(WARNED.load(Ordering::Relaxed));
    }

    #[cfg(not(windows))]
    #[test]
    fn toast_show_is_unsupported_off_windows() {
        set_app_user_model_id("com.atlasterm.windows.test");
        let sender = ToastSender::new("com.atlasterm.windows.test");
        let result = sender.show("<not-xml".to_string(), Box::new(|| {}));
        assert_eq!(result, Err(ToastError::Unsupported));
    }
}
