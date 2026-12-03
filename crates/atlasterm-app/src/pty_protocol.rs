//! Binary PTY channel framing and per-pane credit/ACK backpressure.

use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::Notify;

/// Maximum unacknowledged PTY bytes allowed in flight per pane (512 KB).
pub const MAX_IN_FLIGHT_BYTES: usize = 512 * 1024;
/// Maximum payload size for a single batched PTY output frame (32 KB).
pub const BATCH_MAX_BYTES: usize = 32 * 1024;
/// Coalescing window before flushing a partial PTY output batch (~4-8 ms).
pub const BATCH_FLUSH_INTERVAL: Duration = Duration::from_millis(6);
/// Debounce interval for `ResizePseudoConsole` calls to avoid ConPTY redraw flicker.
pub const RESIZE_DEBOUNCE_INTERVAL: Duration = Duration::from_millis(50);

/// Binary frame tag: `[0x01, seq_be_4bytes, ...raw_pty_bytes]`.
pub const FRAME_OUTPUT: u8 = 0x01;
/// Binary frame tag: `[0x02, exit_code_i32_be_4bytes]`.
pub const FRAME_EXITED: u8 = 0x02;
/// Binary frame tag: `[0x03, ...utf8_error_message]`.
pub const FRAME_ERROR: u8 = 0x03;
/// Binary frame tag: `[0x04, ...utf8_title]`.
pub const FRAME_TITLE: u8 = 0x04;

pub fn encode_output(seq: u32, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(5 + payload.len());
    frame.push(FRAME_OUTPUT);
    frame.extend_from_slice(&seq.to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}

pub fn encode_exited(exit_code: i32) -> Vec<u8> {
    let mut frame = Vec::with_capacity(5);
    frame.push(FRAME_EXITED);
    frame.extend_from_slice(&exit_code.to_be_bytes());
    frame
}

pub fn encode_error(message: &str) -> Vec<u8> {
    let bytes = message.as_bytes();
    let mut frame = Vec::with_capacity(1 + bytes.len());
    frame.push(FRAME_ERROR);
    frame.extend_from_slice(bytes);
    frame
}

pub fn encode_title(title: &str) -> Vec<u8> {
    let bytes = title.as_bytes();
    let mut frame = Vec::with_capacity(1 + bytes.len());
    frame.push(FRAME_TITLE);
    frame.extend_from_slice(bytes);
    frame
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

    /// Releases `bytes` acknowledged by the frontend renderer and wakes waiters.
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

    #[test]
    fn binary_frames_encode_expected_headers() {
        let out = encode_output(42, b"hello");
        assert_eq!(out[0], FRAME_OUTPUT);
        assert_eq!(u32::from_be_bytes([out[1], out[2], out[3], out[4]]), 42);
        assert_eq!(&out[5..], b"hello");

        let exited = encode_exited(-1);
        assert_eq!(exited[0], FRAME_EXITED);
        assert_eq!(
            i32::from_be_bytes([exited[1], exited[2], exited[3], exited[4]]),
            -1
        );

        let err = encode_error("boom");
        assert_eq!(err[0], FRAME_ERROR);
        assert_eq!(&err[1..], b"boom");

        let title = encode_title("PowerShell");
        assert_eq!(title[0], FRAME_TITLE);
        assert_eq!(&title[1..], b"PowerShell");
    }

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
