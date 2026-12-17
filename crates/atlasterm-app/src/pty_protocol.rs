//! In-process PTY output events and per-pane credit/ACK backpressure.

use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::Notify;

/// Maximum unacknowledged PTY bytes allowed in flight per pane (512 KB).
pub const MAX_IN_FLIGHT_BYTES: usize = 512 * 1024;
/// Maximum size of a single batched PTY output event (32 KB).
pub const BATCH_MAX_BYTES: usize = 32 * 1024;
/// Coalescing window before flushing a partial PTY output batch (~4-8 ms).
pub const BATCH_FLUSH_INTERVAL: Duration = Duration::from_millis(6);
/// Debounce interval for `ResizePseudoConsole` calls to avoid ConPTY redraw flicker.
pub const RESIZE_DEBOUNCE_INTERVAL: Duration = Duration::from_millis(50);

/// What a pane's output pipeline reports to the native shell. The shell never receives the
/// raw bytes: it reads `PaneHost::surface_snapshot` in-process and acknowledges `bytes` once the
/// batch has been rendered (credit/ACK backpressure).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneEvent {
    /// A batch of `bytes` raw PTY bytes reached the VT shadow (sequence number `seq`).
    Output { seq: u32, bytes: usize },
    /// The OSC window title changed.
    Title(String),
    /// The shell process exited with `code`.
    Exited(i32),
}

#[derive(Debug)]
struct CreditState {
    in_flight: usize,
    closed: bool,
}

/// Async credit/ACK tracker bounding in-flight PTY output bytes per pane.
pub struct InFlightCredit {
    max_bytes: usize,
    state: Mutex<CreditState>,
    notify: Notify,
}

impl InFlightCredit {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(1),
            state: Mutex::new(CreditState {
                in_flight: 0,
                closed: false,
            }),
            notify: Notify::new(),
        }
    }

    /// Waits until in-flight bytes drop below the budget, then reserves `bytes`.
    /// Returns `false` if the pane has been closed.
    pub async fn acquire(&self, bytes: usize) -> bool {
        loop {
            let notified = {
                let mut guard = self.state.lock().expect("credit mutex poisoned");
                if guard.closed {
                    return false;
                }
                if guard.in_flight < self.max_bytes {
                    guard.in_flight = guard.in_flight.saturating_add(bytes);
                    return true;
                }
                self.notify.notified()
            };
            notified.await;
        }
    }

    /// Releases `bytes` acknowledged by the shell renderer and wakes waiters.
    pub fn ack(&self, bytes: usize) -> usize {
        let remaining = {
            let mut guard = self.state.lock().expect("credit mutex poisoned");
            guard.in_flight = guard.in_flight.saturating_sub(bytes);
            guard.in_flight
        };
        self.notify.notify_waiters();
        remaining
    }

    /// Marks the pane closed and unblocks any task waiting on credit.
    pub fn close(&self) {
        {
            let mut guard = self.state.lock().expect("credit mutex poisoned");
            guard.closed = true;
        }
        self.notify.notify_waiters();
    }

    #[cfg(test)]
    pub fn in_flight(&self) -> usize {
        self.state.lock().expect("credit mutex poisoned").in_flight
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::time::timeout;

    #[tokio::test]
    async fn in_flight_credit_blocks_at_cap_and_resumes_on_ack() {
        let credit = Arc::new(InFlightCredit::new(1024));
        assert!(credit.acquire(1024).await);
        assert_eq!(credit.in_flight(), 1024);

        let credit_clone = Arc::clone(&credit);
        let waiter = tokio::spawn(async move { credit_clone.acquire(256).await });

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!waiter.is_finished(), "acquire should block while at cap");

        assert_eq!(credit.ack(512), 512);
        let acquired = timeout(Duration::from_secs(1), waiter)
            .await
            .expect("waiter should resume after ack")
            .expect("task should succeed");
        assert!(acquired);
        assert_eq!(credit.in_flight(), 768);
    }

    #[tokio::test]
    async fn in_flight_credit_unblocks_with_false_on_close() {
        let credit = Arc::new(InFlightCredit::new(64));
        assert!(credit.acquire(64).await);

        let credit_clone = Arc::clone(&credit);
        let waiter = tokio::spawn(async move { credit_clone.acquire(32).await });

        tokio::time::sleep(Duration::from_millis(20)).await;
        credit.close();

        let acquired = timeout(Duration::from_secs(1), waiter)
            .await
            .expect("waiter should unblock on close")
            .expect("task should succeed");
        assert!(!acquired);
    }
}
