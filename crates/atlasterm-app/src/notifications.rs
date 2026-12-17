//! Agent attention notifications (spec 05): one `NotificationService` that routes explicit and
//! policy-driven notifications to in-app toasts, Windows toasts and audio cues, and a 250 ms loop
//! that diffs the session snapshot, then refreshes the tray menu/tooltip and the window title.
//!
//! All decisions live in `atlasterm_core::notify`; this module only wires them to Tauri and
//! `atlasterm-win` through the injectable [`NotificationSinks`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use atlasterm_core::agents::AgentState;
use atlasterm_core::config::ConfigStore;
use atlasterm_core::notify::{
    build_tray_menu, effective_sound, focused_pane_id, main_window_title, route, summarize,
    toast_xml, tooltip, FocusContext, NotificationPolicy, NotificationPrefs, NotificationSound,
    NotificationStyle, TrayEntry,
};
use atlasterm_core::session::Session;
use atlasterm_win::toast::ToastSender;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, UserAttentionType};

use crate::session_manager::SessionManager;

/// Polling cadence of the notification loop.
pub const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Payload of the `"notification-toast"` Tauri event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToastPayload {
    pub id: String,
    pub title: String,
    pub body: Option<String>,
    /// `"none" | "done" | "request"`.
    pub sound: String,
    pub pane_id: Option<String>,
    pub source: String,
    pub created_at_ms: u64,
}

/// Delivery side effects, abstracted so the service is testable headlessly.
pub trait NotificationSinks: Send + Sync {
    /// Emits an in-app toast.
    fn emit_toast(&self, payload: ToastPayload);
    /// Shows a native Windows toast; returns false when it could not be delivered.
    fn show_system(&self, title: &str, body: Option<&str>, pane_id: Option<&str>) -> bool;
    /// Plays an audio cue (never called with `NotificationSound::None`).
    fn play_sound(&self, sound: NotificationSound);
    /// Flashes the taskbar button of the main window.
    fn request_attention(&self);
}

pub type PrefsProvider = Arc<dyn Fn() -> NotificationPrefs + Send + Sync>;
pub type WindowActiveProvider = Arc<dyn Fn() -> bool + Send + Sync>;

/// Last tray/title model applied, so the loop only touches the OS when something changed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedShell {
    menu: Vec<TrayEntry>,
    tooltip: String,
    title: String,
}

pub struct NotificationService {
    sinks: Arc<dyn NotificationSinks>,
    prefs: PrefsProvider,
    window_active: WindowActiveProvider,
    env_disable_sound: Option<String>,
    policy: Mutex<NotificationPolicy>,
    applied: Mutex<Option<AppliedShell>>,
    stopped: AtomicBool,
    app_cell: Arc<OnceLock<AppHandle>>,
}

impl NotificationService {
    pub fn new(
        sinks: Arc<dyn NotificationSinks>,
        prefs: PrefsProvider,
        window_active: WindowActiveProvider,
        env_disable_sound: Option<String>,
    ) -> Self {
        Self::with_app_cell(
            sinks,
            prefs,
            window_active,
            env_disable_sound,
            Arc::new(OnceLock::new()),
        )
    }

    fn with_app_cell(
        sinks: Arc<dyn NotificationSinks>,
        prefs: PrefsProvider,
        window_active: WindowActiveProvider,
        env_disable_sound: Option<String>,
        app_cell: Arc<OnceLock<AppHandle>>,
    ) -> Self {
        Self {
            sinks,
            prefs,
            window_active,
            env_disable_sound,
            policy: Mutex::new(NotificationPolicy::new()),
            applied: Mutex::new(None),
            stopped: AtomicBool::new(false),
            app_cell,
        }
    }

    /// Production service: Tauri/WinRT sinks, live prefs from `config`, and the main window's
    /// focus state. The `AppHandle` is bound by [`NotificationService::start`].
    pub fn for_app(config: Arc<ConfigStore>) -> Self {
        let cell: Arc<OnceLock<AppHandle>> = Arc::new(OnceLock::new());
        let sinks = Arc::new(TauriSinks {
            app: Arc::clone(&cell),
            toasts: OnceLock::new(),
        });
        let prefs: PrefsProvider = Arc::new(move || NotificationPrefs::from(&config.load()));
        let active_cell = Arc::clone(&cell);
        let window_active: WindowActiveProvider =
            Arc::new(move || active_cell.get().is_some_and(main_window_active));
        Self::with_app_cell(
            sinks,
            prefs,
            window_active,
            std::env::var("ATLASTERM_DISABLE_SOUND").ok(),
            cell,
        )
    }

    /// Delivers one notification through `route(style, window_active)` and `effective_sound`.
    /// Explicit callers (`notification.show`, the test button) skip the transition policy.
    pub fn show(
        &self,
        title: impl Into<String>,
        body: Option<String>,
        sound: NotificationSound,
        pane_id: Option<String>,
        source: &str,
        agent_kind: Option<&str>,
    ) {
        let prefs = (self.prefs)();
        self.deliver(
            &prefs,
            title.into(),
            body,
            sound,
            pane_id,
            source,
            agent_kind,
        );
    }

    /// The Settings "Send test notification" button: like [`show`](Self::show), but routes as
    /// `Auto` when notifications are `Off` so it always shows something.
    pub fn show_test(&self) {
        let mut prefs = (self.prefs)();
        if prefs.style == NotificationStyle::Off {
            prefs.style = NotificationStyle::Auto;
        }
        self.deliver(
            &prefs,
            "AtlasTerm".to_string(),
            Some("Test notification".to_string()),
            NotificationSound::Done,
            None,
            "settings",
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn deliver(
        &self,
        prefs: &NotificationPrefs,
        title: String,
        body: Option<String>,
        sound: NotificationSound,
        pane_id: Option<String>,
        source: &str,
        agent_kind: Option<&str>,
    ) {
        let window_active = (self.window_active)();
        let channels = route(prefs.style, window_active);
        if !channels.in_app && !channels.system {
            return;
        }
        let cue = effective_sound(sound, prefs, agent_kind, self.env_disable_sound.as_deref());
        if channels.system {
            let delivered = self
                .sinks
                .show_system(&title, body.as_deref(), pane_id.as_deref());
            if !delivered && !window_active {
                self.sinks.request_attention();
            }
        }
        if channels.in_app {
            self.sinks.emit_toast(ToastPayload {
                id: uuid::Uuid::new_v4().to_string(),
                title,
                body,
                sound: cue.as_str().to_string(),
                pane_id,
                source: source.to_string(),
                created_at_ms: now_ms(),
            });
        }
        if cue != NotificationSound::None {
            self.sinks.play_sound(cue);
        }
    }

    /// Feeds one session snapshot through the policy and delivers what falls due. Returns true
    /// when a Blocked notification fired while the main window was inactive.
    pub fn observe(&self, session: &Session, now_ms: u64) -> bool {
        let prefs = (self.prefs)();
        let window_active = (self.window_active)();
        let focus = FocusContext {
            window_active,
            focused_pane_id: focused_pane_id(session),
        };
        let due = self
            .policy
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .observe(session, &focus, &prefs, now_ms);
        let mut needs_attention = false;
        for n in due {
            if n.state == AgentState::Blocked && !window_active {
                needs_attention = true;
            }
            self.deliver(
                &prefs,
                n.title,
                Some(n.body),
                n.sound,
                Some(n.pane_id),
                "agent",
                Some(n.kind_id.as_str()),
            );
        }
        needs_attention
    }

    /// Starts the 250 ms loop. Binds `app_handle` for the production sinks.
    pub fn start(self: &Arc<Self>, app_handle: AppHandle) {
        let _ = self.app_cell.set(app_handle.clone());
        let service = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let mut interval = tokio::time::interval(POLL_INTERVAL);
            while !service.stopped.load(Ordering::SeqCst) {
                interval.tick().await;
                if service.stopped.load(Ordering::SeqCst) {
                    break;
                }
                let svc = Arc::clone(&service);
                let app = app_handle.clone();
                let _ = tokio::task::spawn_blocking(move || svc.tick(&app)).await;
            }
        });
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    fn tick(&self, app: &AppHandle) {
        let Some(state) = app.try_state::<crate::AppState>() else {
            return;
        };
        let session = state.sessions.snapshot().session;
        if self.observe(&session, now_ms()) {
            if let Some(main) = app.get_webview_window("main") {
                let _ = main.request_user_attention(Some(UserAttentionType::Informational));
            }
        }
        self.refresh_shell(app, &session);
    }

    /// Applies the tray menu, tooltip and window title when their model changed.
    fn refresh_shell(&self, app: &AppHandle, session: &Session) {
        let summary = summarize(session);
        let next = AppliedShell {
            menu: build_tray_menu(session),
            tooltip: tooltip(&summary),
            title: main_window_title(session, summary.blocked),
        };
        let mut applied = self.applied.lock().unwrap_or_else(|e| e.into_inner());
        let prev = applied.as_ref();
        if let Some(tray) = app.tray_by_id(crate::tray::TRAY_ID) {
            if prev.map(|p| &p.menu) != Some(&next.menu) {
                match crate::tray::build_menu(app, &next.menu) {
                    Ok(menu) => {
                        let _ = tray.set_menu(Some(menu));
                    }
                    Err(err) => tracing::warn!(error = %err, "failed to build tray menu"),
                }
            }
            if prev.map(|p| &p.tooltip) != Some(&next.tooltip) {
                let _ = tray.set_tooltip(Some(&next.tooltip));
            }
        }
        if prev.map(|p| &p.title) != Some(&next.title) {
            if let Some(main) = app.get_webview_window("main") {
                let _ = main.set_title(&next.title);
            }
        }
        *applied = Some(next);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

/// True when the main window is focused, visible and not minimized.
pub fn main_window_active(app: &AppHandle) -> bool {
    app.get_webview_window("main").is_some_and(|w| {
        w.is_focused().unwrap_or(false)
            && w.is_visible().unwrap_or(false)
            && !w.is_minimized().unwrap_or(true)
    })
}

/// Unminimizes, shows and focuses the main window.
pub fn show_main_window(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
    }
}

/// Shows the main window, focuses `pane_id` (selecting its tab and section) and emits
/// `"session-updated"`. Shared by toast activation, in-tray agent rows and the toast click.
pub fn focus_pane_from_shell(app: &AppHandle, pane_id: &str) {
    show_main_window(app);
    if let Some(state) = app.try_state::<crate::AppState>() {
        let payload = focus_pane(&state.sessions, pane_id);
        let _ = app.emit("session-updated", payload);
    }
}

fn focus_pane(
    sessions: &SessionManager,
    pane_id: &str,
) -> crate::session_manager::SessionStatePayload {
    sessions.mutate(|m| atlasterm_core::session::MutationOutcome {
        changed: m.focus_pane(pane_id),
        ..Default::default()
    })
}

/// Production sinks over a lazily bound `AppHandle` and a lazily created `ToastSender`.
struct TauriSinks {
    app: Arc<OnceLock<AppHandle>>,
    toasts: OnceLock<ToastSender>,
}

impl NotificationSinks for TauriSinks {
    fn emit_toast(&self, payload: ToastPayload) {
        if let Some(app) = self.app.get() {
            let _ = app.emit("notification-toast", payload);
        }
    }

    fn show_system(&self, title: &str, body: Option<&str>, pane_id: Option<&str>) -> bool {
        let Some(app) = self.app.get() else {
            return false;
        };
        let sender = self
            .toasts
            .get_or_init(|| ToastSender::new(&app.config().identifier));
        let xml = toast_xml(title, body, pane_id.unwrap_or(""));
        let handle = app.clone();
        let pane = pane_id.map(str::to_string);
        sender
            .show(
                xml,
                Box::new(move || match pane.as_deref() {
                    Some(id) => focus_pane_from_shell(&handle, id),
                    None => show_main_window(&handle),
                }),
            )
            .is_ok()
    }

    fn play_sound(&self, sound: NotificationSound) {
        atlasterm_win::sound::play_cue(sound);
    }

    fn request_attention(&self) {
        if let Some(main) = self.app.get().and_then(|a| a.get_webview_window("main")) {
            let _ = main.request_user_attention(Some(UserAttentionType::Informational));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type SystemCall = (String, Option<String>, Option<String>);

    #[derive(Default)]
    struct FakeSinks {
        toasts: Mutex<Vec<ToastPayload>>,
        system: Mutex<Vec<SystemCall>>,
        sounds: Mutex<Vec<NotificationSound>>,
        attention: Mutex<usize>,
        system_ok: bool,
    }

    impl NotificationSinks for FakeSinks {
        fn emit_toast(&self, payload: ToastPayload) {
            self.toasts.lock().unwrap().push(payload);
        }
        fn show_system(&self, title: &str, body: Option<&str>, pane_id: Option<&str>) -> bool {
            self.system.lock().unwrap().push((
                title.to_string(),
                body.map(str::to_string),
                pane_id.map(str::to_string),
            ));
            self.system_ok
        }
        fn play_sound(&self, sound: NotificationSound) {
            self.sounds.lock().unwrap().push(sound);
        }
        fn request_attention(&self) {
            *self.attention.lock().unwrap() += 1;
        }
    }

    fn service(
        style: NotificationStyle,
        active: bool,
        system_ok: bool,
        env: Option<&str>,
    ) -> (NotificationService, Arc<FakeSinks>) {
        let sinks = Arc::new(FakeSinks {
            system_ok,
            ..FakeSinks::default()
        });
        let prefs = NotificationPrefs {
            style,
            ..NotificationPrefs::default()
        };
        let svc = NotificationService::new(
            Arc::clone(&sinks) as Arc<dyn NotificationSinks>,
            Arc::new(move || prefs.clone()),
            Arc::new(move || active),
            env.map(str::to_string),
        );
        (svc, sinks)
    }

    fn show_cli(svc: &NotificationService) {
        svc.show(
            "hi",
            Some("test".into()),
            NotificationSound::Done,
            Some("pane-1".into()),
            "cli",
            None,
        );
    }

    #[test]
    fn notifications_auto_inactive_uses_system_only() {
        let (svc, sinks) = service(NotificationStyle::Auto, false, true, None);
        show_cli(&svc);
        assert_eq!(sinks.system.lock().unwrap().len(), 1);
        assert!(sinks.toasts.lock().unwrap().is_empty());
        assert_eq!(*sinks.sounds.lock().unwrap(), vec![NotificationSound::Done]);
        assert_eq!(*sinks.attention.lock().unwrap(), 0);
    }

    #[test]
    fn notifications_auto_active_uses_in_app_only() {
        let (svc, sinks) = service(NotificationStyle::Auto, true, true, None);
        show_cli(&svc);
        assert!(sinks.system.lock().unwrap().is_empty());
        let toasts = sinks.toasts.lock().unwrap();
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].source, "cli");
        assert_eq!(toasts[0].sound, "done");
        assert_eq!(toasts[0].pane_id.as_deref(), Some("pane-1"));
    }

    #[test]
    fn notifications_both_hits_both_and_plays_once() {
        let (svc, sinks) = service(NotificationStyle::Both, false, true, None);
        show_cli(&svc);
        assert_eq!(sinks.system.lock().unwrap().len(), 1);
        assert_eq!(sinks.toasts.lock().unwrap().len(), 1);
        assert_eq!(sinks.sounds.lock().unwrap().len(), 1);
    }

    #[test]
    fn notifications_off_hits_nothing() {
        let (svc, sinks) = service(NotificationStyle::Off, false, true, None);
        show_cli(&svc);
        assert!(sinks.system.lock().unwrap().is_empty());
        assert!(sinks.toasts.lock().unwrap().is_empty());
        assert!(sinks.sounds.lock().unwrap().is_empty());
    }

    #[test]
    fn notifications_env_disable_sound_is_silent() {
        let (svc, sinks) = service(NotificationStyle::Both, true, true, Some("1"));
        show_cli(&svc);
        assert!(sinks.sounds.lock().unwrap().is_empty());
        assert_eq!(sinks.toasts.lock().unwrap()[0].sound, "none");
    }

    #[test]
    fn notifications_failed_system_requests_attention_when_inactive() {
        let (svc, sinks) = service(NotificationStyle::SystemOnly, false, false, None);
        show_cli(&svc);
        assert_eq!(*sinks.attention.lock().unwrap(), 1);

        let (svc, sinks) = service(NotificationStyle::SystemOnly, true, false, None);
        show_cli(&svc);
        assert_eq!(*sinks.attention.lock().unwrap(), 0);
    }

    #[test]
    fn notifications_test_button_routes_auto_when_off() {
        let (svc, sinks) = service(NotificationStyle::Off, true, true, None);
        svc.show_test();
        let toasts = sinks.toasts.lock().unwrap();
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].title, "AtlasTerm");
        assert_eq!(toasts[0].source, "settings");
    }
}
