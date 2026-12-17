//! AtlasSuite update notice: wraps the core `UpdateChecker` with WinHTTP, the system clock and
//! `config.json`, runs the launch / hourly checks off the UI thread, and exposes the notice
//! commands. The app never downloads or installs anything itself; it only opens the
//! allow-listed download URL in the browser.

use atlasterm_core::config::ConfigStore;
use atlasterm_core::registry::unix_now_secs;
use atlasterm_core::update::{
    UpdateChecker, UpdateClock, UpdateInfo, UpdateOutcome, UpdatePolicy, UpdateStateStore,
    UpdateTrigger, FEED_URL, LAUNCH_DELAY_SECS,
};
use atlasterm_win::http_fetch::WinHttpFetcher;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};
use tracing::{debug, warn};

use crate::AppState;

/// How often the background loop asks the checker whether a scheduled check is due.
const SCHEDULE_TICK_SECS: u64 = 3_600;

/// Debug-only override for the feed, so the flow can be exercised against a local server.
const FEED_OVERRIDE_ENV: &str = "ATLASTERM_UPDATE_FEED_URL";

/// An update the UI should present, either as a dialog or as the 28 px banner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateNotice {
    pub info: UpdateInfo,
    /// `"dialog"` or `"banner"`.
    pub presentation: String,
}

/// Result of `update_check_now`.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheckResult {
    /// `"available"`, `"upToDate"` or `"failed"`.
    pub status: &'static str,
    pub info: Option<UpdateInfo>,
    pub current: String,
}

struct SystemClock;

impl UpdateClock for SystemClock {
    fn now_unix(&self) -> f64 {
        unix_now_secs()
    }
}

/// `UpdateStateStore` backed by `config.json`.
struct ConfigUpdateState(Arc<ConfigStore>);

impl UpdateStateStore for ConfigUpdateState {
    fn automatically_check(&self) -> bool {
        self.0.load().update_automatically_check
    }

    fn skipped_version(&self) -> Option<String> {
        self.0.load().update_skipped_version
    }

    fn last_check(&self) -> Option<f64> {
        self.0.load().update_last_check_unix
    }

    fn set_last_check(&self, unix: f64) {
        if let Err(err) = self.0.update(|cfg| cfg.update_last_check_unix = Some(unix)) {
            warn!(error = %err, "failed saving update_last_check_unix");
        }
    }
}

/// Picks the feed URL: `FEED_URL`, or in debug builds a non-empty `ATLASTERM_UPDATE_FEED_URL`
/// that is https or http on localhost / 127.0.0.1.
pub fn feed_url(is_debug_build: bool, override_value: Option<&str>) -> String {
    if is_debug_build {
        if let Some(value) = override_value.map(str::trim).filter(|v| !v.is_empty()) {
            let lower = value.to_ascii_lowercase();
            if lower.starts_with("https://")
                || lower.starts_with("http://127.0.0.1")
                || lower.starts_with("http://localhost")
            {
                return value.to_string();
            }
        }
    }
    FEED_URL.to_string()
}

pub struct UpdateService {
    checker: Mutex<UpdateChecker>,
    running: AtomicBool,
    current_notice: Mutex<Option<UpdateNotice>>,
    config: Arc<ConfigStore>,
}

impl UpdateService {
    pub fn new(config: Arc<ConfigStore>) -> Self {
        let is_debug_build = cfg!(debug_assertions);
        let feed = feed_url(
            is_debug_build,
            std::env::var(FEED_OVERRIDE_ENV).ok().as_deref(),
        );
        let checker = UpdateChecker::new(
            Arc::new(WinHttpFetcher::new()),
            Arc::new(SystemClock),
            Arc::new(ConfigUpdateState(Arc::clone(&config))),
            atlasterm_core::VERSION,
            is_debug_build,
            feed,
        );
        Self {
            checker: Mutex::new(checker),
            running: AtomicBool::new(false),
            current_notice: Mutex::new(None),
            config,
        }
    }

    /// Runs one check. Returns `None` when another check is already running.
    fn run_check(&self, trigger: UpdateTrigger) -> Option<UpdateOutcome> {
        if self.running.swap(true, Ordering::SeqCst) {
            return None;
        }
        let outcome = self
            .checker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .check(trigger);
        self.running.store(false, Ordering::SeqCst);
        Some(outcome)
    }

    fn handle_automatic(&self, app: &AppHandle, outcome: Option<UpdateOutcome>) {
        match outcome {
            Some(UpdateOutcome::Dialog(info)) => self.publish(app, info, "dialog"),
            Some(UpdateOutcome::Banner(info)) => self.publish(app, info, "banner"),
            Some(other) => debug!(outcome = ?other, "update check finished"),
            None => debug!("update check skipped; another check is running"),
        }
    }

    fn publish(&self, app: &AppHandle, info: UpdateInfo, presentation: &str) {
        let notice = UpdateNotice {
            info,
            presentation: presentation.to_string(),
        };
        *self
            .current_notice
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(notice.clone());
        let _ = app.emit("update-available", notice);
    }

    pub fn current_notice(&self) -> Option<UpdateNotice> {
        self.current_notice
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Schedules the launch check after `LAUNCH_DELAY_SECS`, then an hourly `Scheduled` check
    /// (the checker decides whether one is actually due).
    pub fn start(self: &Arc<Self>, app: AppHandle) {
        let service = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(LAUNCH_DELAY_SECS)).await;
            let mut trigger = UpdateTrigger::Launch;
            loop {
                let svc = Arc::clone(&service);
                let outcome = tokio::task::spawn_blocking(move || svc.run_check(trigger))
                    .await
                    .unwrap_or_else(|err| {
                        warn!(error = %err, "update check task failed");
                        Some(UpdateOutcome::Failed)
                    });
                service.handle_automatic(&app, outcome);
                trigger = UpdateTrigger::Scheduled;
                tokio::time::sleep(Duration::from_secs(SCHEDULE_TICK_SECS)).await;
            }
        });
    }
}

fn check_result(outcome: Option<UpdateOutcome>, current: String) -> UpdateCheckResult {
    let (status, info) = match outcome {
        Some(UpdateOutcome::Dialog(info)) | Some(UpdateOutcome::Banner(info)) => {
            ("available", Some(info))
        }
        Some(UpdateOutcome::UpToDate) => ("upToDate", None),
        Some(UpdateOutcome::Failed) | Some(UpdateOutcome::NotChecked) | None => ("failed", None),
    };
    UpdateCheckResult {
        status,
        info,
        current,
    }
}

#[tauri::command]
pub async fn update_check_now(state: State<'_, AppState>) -> Result<UpdateCheckResult, String> {
    let service = Arc::clone(&state.updates);
    let outcome = tokio::task::spawn_blocking(move || {
        // A manual check waits for a running automatic one instead of being dropped.
        for _ in 0..600 {
            if let Some(outcome) = service.run_check(UpdateTrigger::Manual) {
                return Some(outcome);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    })
    .await
    .map_err(|err| err.to_string())?;
    Ok(check_result(outcome, atlasterm_core::VERSION.to_string()))
}

#[tauri::command]
pub fn update_current_notice(state: State<'_, AppState>) -> Option<UpdateNotice> {
    state.updates.current_notice()
}

#[tauri::command]
pub fn update_show_banner(app: AppHandle, state: State<'_, AppState>, info: UpdateInfo) {
    state.updates.publish(&app, info, "banner");
}

#[tauri::command]
pub fn update_skip_version(
    app: AppHandle,
    state: State<'_, AppState>,
    version: String,
) -> Result<(), String> {
    let service = &state.updates;
    let cfg = service
        .config
        .update(|cfg| cfg.update_skipped_version = Some(version.clone()))
        .map_err(|err| err.to_string())?;
    {
        let mut notice = service
            .current_notice
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if notice.as_ref().is_some_and(|n| n.info.version == version) {
            *notice = None;
        }
    }
    let _ = app.emit("config-changed", cfg);
    Ok(())
}

#[tauri::command]
pub fn update_open_download(url: String) -> Result<(), String> {
    if !UpdatePolicy::is_allowed_download(&url) {
        return Err("download URL is not on the AtlasSuite allow-list".to_string());
    }
    atlasterm_win::shell_ui::open_url(&url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_override_only_in_debug_and_only_safe_schemes() {
        assert_eq!(
            feed_url(false, Some("https://example.com/v.json")),
            FEED_URL
        );
        assert_eq!(
            feed_url(true, Some("https://example.com/v.json")),
            "https://example.com/v.json"
        );
        assert_eq!(
            feed_url(true, Some("http://127.0.0.1:7300/v.json")),
            "http://127.0.0.1:7300/v.json"
        );
        assert_eq!(
            feed_url(true, Some("http://localhost:7300/v.json")),
            "http://localhost:7300/v.json"
        );
        assert_eq!(feed_url(true, Some("http://example.com/v.json")), FEED_URL);
        assert_eq!(feed_url(true, Some("  ")), FEED_URL);
        assert_eq!(feed_url(true, None), FEED_URL);
    }

    #[test]
    fn check_result_maps_outcomes() {
        let info = UpdateInfo {
            current: "0.1.0".into(),
            version: "0.2.0".into(),
            released: None,
            download_url: "https://github.com/dogbewX/AtlasSuite/raw/main/x.exe".into(),
        };
        let r = check_result(Some(UpdateOutcome::Dialog(info.clone())), "0.1.0".into());
        assert_eq!(r.status, "available");
        assert_eq!(r.info, Some(info));
        assert_eq!(
            check_result(Some(UpdateOutcome::UpToDate), "0.1.0".into()).status,
            "upToDate"
        );
        assert_eq!(
            check_result(Some(UpdateOutcome::Failed), "0.1.0".into()).status,
            "failed"
        );
        assert_eq!(check_result(None, "0.1.0".into()).status, "failed");
    }

    #[test]
    fn open_download_rejects_urls_off_the_allow_list() {
        assert!(update_open_download("https://evil.example.com/x.exe".into()).is_err());
        assert!(update_open_download("http://github.com/dogbewX/AtlasSuite/x.exe".into()).is_err());
    }
}
