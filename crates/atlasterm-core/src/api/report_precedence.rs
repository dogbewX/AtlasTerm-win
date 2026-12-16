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

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeClock(Duration);
    impl Clock for FakeClock {
        fn now(&self) -> Duration {
            self.0
        }
    }

    fn may(last: Option<u64>, cadence: Option<u64>, now: u64) -> bool {
        detection_may_override(
            last.map(Duration::from_secs),
            cadence.map(Duration::from_secs),
            &FakeClock(Duration::from_secs(now)),
        )
    }

    #[test]
    fn report_precedence_no_report_allows_detection() {
        assert!(may(None, None, 100));
    }

    #[test]
    fn report_precedence_five_second_window() {
        assert!(!may(Some(100), None, 100));
        assert!(!may(Some(100), None, 105));
        assert!(may(Some(100), None, 106));
    }

    #[test]
    fn report_precedence_cadence_up_to_30s_holds() {
        assert!(!may(Some(100), Some(20), 120));
        assert!(may(Some(100), Some(20), 121));
        assert!(!may(Some(100), Some(30), 130));
        assert!(may(Some(100), Some(30), 131));
    }

    #[test]
    fn report_precedence_slow_cadence_ignored() {
        assert!(may(Some(100), Some(60), 106));
    }

    #[test]
    fn report_precedence_clock_going_backwards_holds() {
        assert!(!may(Some(100), None, 50));
    }
}
