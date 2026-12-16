//! AtlasSuite update notice: version rules, tolerant `versions.json` parsing, download
//! allow-list and the check scheduler. Pure Rust port of the macOS `Update/` kit; the app only
//! ever opens an allow-listed download URL in the browser and never installs anything itself.

pub mod checker;
pub mod manifest;
pub mod policy;
pub mod version;

pub use checker::{
    is_scheduled_check_due, UpdateChecker, UpdateClock, UpdateFetcher, UpdateInfo, UpdateOutcome,
    UpdateStateStore, UpdateTrigger, FAILURE_BACKOFF_SECS, INTERVAL_SECS, LAUNCH_DELAY_SECS,
};
pub use manifest::{UpdateEntry, UpdateManifest, FEED_URL, MAX_MANIFEST_BYTES, SLUG};
pub use policy::UpdatePolicy;
pub use version::AppVersion;
