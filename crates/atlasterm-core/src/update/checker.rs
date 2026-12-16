//! Update check scheduler: first check 5 s after launch, then every 24 h, never sooner than
//! 1 h after a failed attempt. Decides what (if anything) to show; no UI and no I/O of its own.

use serde::{Deserialize, Serialize};
use std::sync::Arc;

use super::manifest::{UpdateManifest, FEED_URL, SLUG};
use super::policy::UpdatePolicy;
use super::version::AppVersion;

pub const LAUNCH_DELAY_SECS: u64 = 5;
pub const INTERVAL_SECS: u64 = 86_400;
pub const FAILURE_BACKOFF_SECS: u64 = 3_600;

/// Fetches a URL, returning `(http_status, body)`.
pub trait UpdateFetcher: Send + Sync {
    fn fetch(&self, url: &str) -> Result<(u16, Vec<u8>), String>;
}

/// Wall clock in Unix seconds.
pub trait UpdateClock: Send + Sync {
    fn now_unix(&self) -> f64;
}

/// Persisted update preferences and the last successful check time.
pub trait UpdateStateStore: Send + Sync {
    fn automatically_check(&self) -> bool;
    fn skipped_version(&self) -> Option<String>;
    fn last_check(&self) -> Option<f64>;
    fn set_last_check(&self, unix: f64);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateTrigger {
    Launch,
    Scheduled,
    Manual,
}

impl UpdateTrigger {
    pub fn is_automatic(self) -> bool {
        self != UpdateTrigger::Manual
    }
}

/// What the UI shows for an available update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current: String,
    pub version: String,
    pub released: Option<String>,
    pub download_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    NotChecked,
    Dialog(UpdateInfo),
    Banner(UpdateInfo),
    UpToDate,
    Failed,
}

/// False within the failure backoff; true when never checked; otherwise true once a full
/// interval has passed since the last successful check.
pub fn is_scheduled_check_due(
    now: f64,
    last_check: Option<f64>,
    last_failed_attempt: Option<f64>,
) -> bool {
    if let Some(failed) = last_failed_attempt {
        if now - failed < FAILURE_BACKOFF_SECS as f64 {
            return false;
        }
    }
    match last_check {
        None => true,
        Some(last) => now - last >= INTERVAL_SECS as f64,
    }
}

pub struct UpdateChecker {
    pub fetcher: Arc<dyn UpdateFetcher>,
    pub clock: Arc<dyn UpdateClock>,
    pub store: Arc<dyn UpdateStateStore>,
    pub current_version: String,
    pub is_debug_build: bool,
    pub feed_url: String,
    pub slug: String,
    /// When the last failed attempt happened (in memory only).
    pub last_failed_attempt: Option<f64>,
}

impl UpdateChecker {
    pub fn new(
        fetcher: Arc<dyn UpdateFetcher>,
        clock: Arc<dyn UpdateClock>,
        store: Arc<dyn UpdateStateStore>,
        current_version: impl Into<String>,
        is_debug_build: bool,
    ) -> Self {
        Self {
            fetcher,
            clock,
            store,
            current_version: current_version.into(),
            is_debug_build,
            feed_url: FEED_URL.to_string(),
            slug: SLUG.to_string(),
            last_failed_attempt: None,
        }
    }

    pub fn with_feed_url(mut self, feed_url: impl Into<String>) -> Self {
        self.feed_url = feed_url.into();
        self
    }

    fn is_automatic_check_allowed(&self) -> bool {
        self.store.automatically_check() && !self.is_debug_build
    }

    /// True when automatic results for `version` are suppressed by the stored skip.
    pub fn is_skipped(&self, version: &str) -> bool {
        let Some(skipped) = self.store.skipped_version() else {
            return false;
        };
        matches!(
            AppVersion::compare(version, &skipped),
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
        )
    }

    pub fn check(&mut self, trigger: UpdateTrigger) -> UpdateOutcome {
        if AppVersion::parse(&self.current_version).is_none() {
            return if trigger == UpdateTrigger::Manual {
                UpdateOutcome::Failed
            } else {
                UpdateOutcome::NotChecked
            };
        }
        match trigger {
            UpdateTrigger::Launch => {
                if !self.is_automatic_check_allowed() {
                    return UpdateOutcome::NotChecked;
                }
            }
            UpdateTrigger::Scheduled => {
                if !self.is_automatic_check_allowed()
                    || !is_scheduled_check_due(
                        self.clock.now_unix(),
                        self.store.last_check(),
                        self.last_failed_attempt,
                    )
                {
                    return UpdateOutcome::NotChecked;
                }
            }
            UpdateTrigger::Manual => {}
        }

        let (status, body) = match self.fetcher.fetch(&self.feed_url) {
            Ok(r) => r,
            Err(_) => return self.fail(),
        };
        let now = self.clock.now_unix();
        match status {
            200 => {}
            404 => {
                self.store.set_last_check(now);
                return UpdateOutcome::UpToDate;
            }
            _ => return self.fail(),
        }
        self.store.set_last_check(now);

        let Some(entry) = UpdateManifest::entry(&body, &self.slug) else {
            return UpdateOutcome::UpToDate;
        };
        if !UpdatePolicy::should_offer(&self.current_version, &entry) {
            return UpdateOutcome::UpToDate;
        }
        if trigger.is_automatic() && self.is_skipped(&entry.version) {
            return UpdateOutcome::UpToDate;
        }
        let info = UpdateInfo {
            current: self.current_version.clone(),
            version: entry.version,
            released: entry.released,
            download_url: entry.download_url,
        };
        if trigger == UpdateTrigger::Scheduled {
            UpdateOutcome::Banner(info)
        } else {
            UpdateOutcome::Dialog(info)
        }
    }

    fn fail(&mut self) -> UpdateOutcome {
        self.last_failed_attempt = Some(self.clock.now_unix());
        UpdateOutcome::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const URL: &str =
        "https://github.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/a.exe";

    struct FakeFetcher(Mutex<Result<(u16, Vec<u8>), String>>, Mutex<u32>);
    impl UpdateFetcher for FakeFetcher {
        fn fetch(&self, _url: &str) -> Result<(u16, Vec<u8>), String> {
            *self.1.lock().unwrap() += 1;
            self.0.lock().unwrap().clone()
        }
    }

    struct FakeClock(Mutex<f64>);
    impl UpdateClock for FakeClock {
        fn now_unix(&self) -> f64 {
            *self.0.lock().unwrap()
        }
    }

    #[derive(Default)]
    struct FakeStore {
        auto: Mutex<bool>,
        skipped: Mutex<Option<String>>,
        last: Mutex<Option<f64>>,
    }
    impl UpdateStateStore for FakeStore {
        fn automatically_check(&self) -> bool {
            *self.auto.lock().unwrap()
        }
        fn skipped_version(&self) -> Option<String> {
            self.skipped.lock().unwrap().clone()
        }
        fn last_check(&self) -> Option<f64> {
            *self.last.lock().unwrap()
        }
        fn set_last_check(&self, unix: f64) {
            *self.last.lock().unwrap() = Some(unix);
        }
    }

    struct Rig {
        fetcher: Arc<FakeFetcher>,
        clock: Arc<FakeClock>,
        store: Arc<FakeStore>,
        checker: UpdateChecker,
    }

    fn feed(version: &str) -> Vec<u8> {
        format!(
            r#"{{"schema":1,"apps":{{"atlasterm":{{"windows":{{"version":"{version}","released":"2026-12-01","installer":"{URL}"}}}}}}}}"#
        )
        .into_bytes()
    }

    fn rig(current: &str, debug: bool, response: Result<(u16, Vec<u8>), String>) -> Rig {
        let fetcher = Arc::new(FakeFetcher(Mutex::new(response), Mutex::new(0)));
        let clock = Arc::new(FakeClock(Mutex::new(1_000_000.0)));
        let store = Arc::new(FakeStore {
            auto: Mutex::new(true),
            ..FakeStore::default()
        });
        let checker = UpdateChecker::new(
            fetcher.clone(),
            clock.clone(),
            store.clone(),
            current,
            debug,
        );
        Rig {
            fetcher,
            clock,
            store,
            checker,
        }
    }

    #[test]
    fn schedule_due_rules() {
        let h = 3_600.0;
        assert!(is_scheduled_check_due(100.0, None, None));
        assert!(!is_scheduled_check_due(23.0 * h, Some(0.0), None));
        assert!(is_scheduled_check_due(24.0 * h, Some(0.0), None));
        assert!(!is_scheduled_check_due(
            48.0 * h,
            Some(0.0),
            Some(48.0 * h - 1_800.0)
        ));
        assert!(is_scheduled_check_due(
            48.0 * h,
            Some(0.0),
            Some(48.0 * h - 61.0 * 60.0)
        ));
    }

    #[test]
    fn launch_not_checked_in_debug_or_when_pref_off() {
        let mut r = rig("0.1.0", true, Ok((200, feed("0.2.0"))));
        assert_eq!(
            r.checker.check(UpdateTrigger::Launch),
            UpdateOutcome::NotChecked
        );
        let mut r2 = rig("0.1.0", false, Ok((200, feed("0.2.0"))));
        *r2.store.auto.lock().unwrap() = false;
        assert_eq!(
            r2.checker.check(UpdateTrigger::Launch),
            UpdateOutcome::NotChecked
        );
        assert_eq!(*r.fetcher.1.lock().unwrap(), 0);
        // Manual always runs.
        assert!(matches!(
            r.checker.check(UpdateTrigger::Manual),
            UpdateOutcome::Dialog(_)
        ));
    }

    #[test]
    fn scheduled_due_window() {
        let mut r = rig("0.1.0", false, Ok((200, feed("0.2.0"))));
        let now = 1_000_000.0;
        *r.store.last.lock().unwrap() = Some(now - 23.0 * 3_600.0);
        assert_eq!(
            r.checker.check(UpdateTrigger::Scheduled),
            UpdateOutcome::NotChecked
        );
        *r.store.last.lock().unwrap() = Some(now - 24.0 * 3_600.0);
        assert!(matches!(
            r.checker.check(UpdateTrigger::Scheduled),
            UpdateOutcome::Banner(_)
        ));
        assert_eq!(r.store.last_check(), Some(now));
    }

    #[test]
    fn outcomes_per_trigger() {
        let mut r = rig("0.1.0", false, Ok((200, feed("0.2.0"))));
        let expected = UpdateInfo {
            current: "0.1.0".into(),
            version: "0.2.0".into(),
            released: Some("2026-12-01".into()),
            download_url: URL.into(),
        };
        assert_eq!(
            r.checker.check(UpdateTrigger::Launch),
            UpdateOutcome::Dialog(expected.clone())
        );
        *r.store.last.lock().unwrap() = None;
        assert_eq!(
            r.checker.check(UpdateTrigger::Scheduled),
            UpdateOutcome::Banner(expected.clone())
        );
        assert_eq!(
            r.checker.check(UpdateTrigger::Manual),
            UpdateOutcome::Dialog(expected)
        );
    }

    #[test]
    fn skipped_version_only_suppresses_automatic() {
        let mut r = rig("0.1.0", false, Ok((200, feed("0.2.0"))));
        *r.store.skipped.lock().unwrap() = Some("0.2.0".into());
        assert_eq!(
            r.checker.check(UpdateTrigger::Launch),
            UpdateOutcome::UpToDate
        );
        *r.store.last.lock().unwrap() = None;
        assert_eq!(
            r.checker.check(UpdateTrigger::Scheduled),
            UpdateOutcome::UpToDate
        );
        assert!(matches!(
            r.checker.check(UpdateTrigger::Manual),
            UpdateOutcome::Dialog(_)
        ));
        *r.store.skipped.lock().unwrap() = Some("0.1.5".into());
        assert!(matches!(
            r.checker.check(UpdateTrigger::Launch),
            UpdateOutcome::Dialog(_)
        ));
    }

    #[test]
    fn not_found_is_up_to_date_and_records_check() {
        let mut r = rig("0.1.0", false, Ok((404, Vec::new())));
        assert_eq!(
            r.checker.check(UpdateTrigger::Manual),
            UpdateOutcome::UpToDate
        );
        assert_eq!(r.store.last_check(), Some(1_000_000.0));
    }

    #[test]
    fn server_error_and_fetch_error_fail_without_recording_check() {
        let mut r = rig("0.1.0", false, Ok((500, Vec::new())));
        assert_eq!(
            r.checker.check(UpdateTrigger::Manual),
            UpdateOutcome::Failed
        );
        assert_eq!(r.store.last_check(), None);
        assert_eq!(r.checker.last_failed_attempt, Some(1_000_000.0));
        // Backoff: scheduled check 30 min later is not due; 61 min later it is.
        *r.clock.0.lock().unwrap() += 1_800.0;
        assert_eq!(
            r.checker.check(UpdateTrigger::Scheduled),
            UpdateOutcome::NotChecked
        );
        *r.clock.0.lock().unwrap() += 31.0 * 60.0;
        assert_eq!(
            r.checker.check(UpdateTrigger::Scheduled),
            UpdateOutcome::Failed
        );

        let mut e = rig("0.1.0", false, Err("offline".into()));
        assert_eq!(
            e.checker.check(UpdateTrigger::Launch),
            UpdateOutcome::Failed
        );
        assert_eq!(e.store.last_check(), None);
    }

    #[test]
    fn no_entry_or_not_newer_is_up_to_date() {
        let mut r = rig("0.2.0", false, Ok((200, feed("0.2.0"))));
        assert_eq!(
            r.checker.check(UpdateTrigger::Manual),
            UpdateOutcome::UpToDate
        );
        let mut r = rig("0.1.0", false, Ok((200, b"{}".to_vec())));
        assert_eq!(
            r.checker.check(UpdateTrigger::Manual),
            UpdateOutcome::UpToDate
        );
    }

    #[test]
    fn uncomparable_current_version() {
        let mut r = rig("dev", false, Ok((200, feed("0.2.0"))));
        assert_eq!(
            r.checker.check(UpdateTrigger::Manual),
            UpdateOutcome::Failed
        );
        assert_eq!(
            r.checker.check(UpdateTrigger::Launch),
            UpdateOutcome::NotChecked
        );
        assert_eq!(*r.fetcher.1.lock().unwrap(), 0);
    }
}
