//! Shared helpers for the spec-04 core acceptance tests (config, eula, update,
//! custom themes, user manifests, session folder reconciliation).
//!
//! Included with `#[path = "support/prefs.rs"] mod support;`. Every place where
//! the spec leaves a constructor shape open is wrapped here so an API detail
//! only needs adjusting in one spot.
#![allow(dead_code)]

use atlasterm_core::config::ConfigStore;
use atlasterm_core::update::{UpdateChecker, UpdateClock, UpdateFetcher, UpdateStateStore};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Fresh, empty temp directory unique to this call.
pub fn temp_dir(label: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("atlasterm-spec04-{label}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

pub fn write(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dir");
    }
    fs::write(path, contents).expect("write file");
}

pub fn read_json(path: &Path) -> serde_json::Value {
    let raw = fs::read_to_string(path).expect("read json file");
    serde_json::from_str(&raw).expect("file holds valid JSON")
}

/// `ConfigStore::new(path)` (spec A.4).
pub fn config_store(path: &Path) -> ConfigStore {
    ConfigStore::new(path.to_path_buf())
}

pub fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

// ---------------------------------------------------------------------------
// Update checker fakes (spec C.10)
// ---------------------------------------------------------------------------

pub const FEED: &str = "https://raw.githubusercontent.com/dogbewX/AtlasSuite/main/versions.json";
pub const HOUR: f64 = 3_600.0;
pub const DAY: f64 = 86_400.0;
pub const T0: f64 = 1_800_000_000.0;

pub struct FakeFetcher {
    pub response: Mutex<Result<(u16, Vec<u8>), String>>,
    pub calls: AtomicUsize,
    pub urls: Mutex<Vec<String>>,
}

impl FakeFetcher {
    pub fn new(response: Result<(u16, Vec<u8>), String>) -> Arc<Self> {
        Arc::new(Self {
            response: Mutex::new(response),
            calls: AtomicUsize::new(0),
            urls: Mutex::new(Vec::new()),
        })
    }
    pub fn set(&self, response: Result<(u16, Vec<u8>), String>) {
        *self.response.lock().unwrap() = response;
    }
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl UpdateFetcher for FakeFetcher {
    fn fetch(&self, url: &str) -> Result<(u16, Vec<u8>), String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.urls.lock().unwrap().push(url.to_string());
        self.response.lock().unwrap().clone()
    }
}

pub struct FakeClock(pub Mutex<f64>);

impl FakeClock {
    pub fn at(now: f64) -> Arc<Self> {
        Arc::new(Self(Mutex::new(now)))
    }
    pub fn set(&self, now: f64) {
        *self.0.lock().unwrap() = now;
    }
}

impl UpdateClock for FakeClock {
    fn now_unix(&self) -> f64 {
        *self.0.lock().unwrap()
    }
}

pub struct FakeState {
    pub auto: Mutex<bool>,
    pub skipped: Mutex<Option<String>>,
    pub last: Mutex<Option<f64>>,
}

impl FakeState {
    pub fn new(auto: bool, skipped: Option<&str>, last: Option<f64>) -> Arc<Self> {
        Arc::new(Self {
            auto: Mutex::new(auto),
            skipped: Mutex::new(skipped.map(str::to_string)),
            last: Mutex::new(last),
        })
    }
    pub fn last(&self) -> Option<f64> {
        *self.last.lock().unwrap()
    }
}

impl UpdateStateStore for FakeState {
    fn automatically_check(&self) -> bool {
        *self.auto.lock().unwrap()
    }
    fn skipped_version(&self) -> Option<String> {
        self.skipped.lock().unwrap().clone()
    }
    fn last_check(&self) -> Option<f64> {
        *self.last.lock().unwrap()
    }
    fn set_last_check(&self, value: f64) {
        *self.last.lock().unwrap() = Some(value);
    }
}

/// Builds an `UpdateChecker` around the fakes (spec C.10 seams).
pub fn checker(
    fetcher: &Arc<FakeFetcher>,
    clock: &Arc<FakeClock>,
    state: &Arc<FakeState>,
    current_version: &str,
    is_debug_build: bool,
) -> UpdateChecker {
    let fetcher: Arc<dyn UpdateFetcher> = fetcher.clone();
    let clock: Arc<dyn UpdateClock> = clock.clone();
    let state: Arc<dyn UpdateStateStore> = state.clone();
    UpdateChecker::new(
        fetcher,
        clock,
        state,
        current_version.to_string(),
        is_debug_build,
        FEED.to_string(),
    )
}

pub const WIN_INSTALLER: &str =
    "https://github.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/AtlasTerm-1.2.0-setup.exe";

/// A feed where AtlasTerm for Windows is at `win_version` (mac stays at 9.9.9).
pub fn feed_with_windows(win_version: &str) -> Vec<u8> {
    serde_json::json!({
        "schema": 1,
        "apps": {
            "atlasterm": {
                "name": "AtlasTerm",
                "version": "9.9.9",
                "released": "2026-11-01",
                "dmg": "https://github.com/dogbewX/AtlasSuite/raw/main/releases/mac/atlasterm/AtlasTerm-9.9.9.dmg",
                "windows": {
                    "version": win_version,
                    "released": "2026-12-01",
                    "installer": WIN_INSTALLER
                }
            }
        }
    })
    .to_string()
    .into_bytes()
}
