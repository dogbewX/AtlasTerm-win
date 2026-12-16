//! Rules for when screen detection may override a directly reported agent state.

use std::time::Duration;

/// Injected monotonic clock; `now` is time since an arbitrary fixed origin.
pub trait Clock: Send + Sync {
    fn now(&self) -> Duration;
}

const REPORT_WINS: Duration = Duration::from_secs(5);
const MAX_CADENCE: Duration = Duration::from_secs(30);

/// Returns true when detection may replace the reported state.
pub fn detection_may_override(
    last_report: Option<Duration>,
    cadence: Option<Duration>,
    clock: &dyn Clock,
) -> bool {
    let Some(last) = last_report else {
        return true;
    };
    let now = clock.now();
    if now < last {
        return false;
    }
    let elapsed = now - last;
    if elapsed <= REPORT_WINS {
        return false;
    }
    match cadence {
        Some(c) if c <= MAX_CADENCE => elapsed > c,
        _ => true,
    }
}
