//! Command-log events and head+tail bounded output capture (spec 27 §B).

use serde::{Deserialize, Serialize};

pub const DEFAULT_HEAD_BYTES: usize = 8 * 1024;
pub const DEFAULT_TAIL_BYTES: usize = 24 * 1024;
pub const OUTPUT_LIMIT_CHOICES_KB: [usize; 3] = [8, 32, 128];
pub const DEFAULT_OUTPUT_LIMIT_KB: usize = 32;

/// Events emitted by [`super::CommandLogParser`] from a pane's raw PTY stream.
#[derive(Debug, Clone, PartialEq)]
pub enum CommandLogEvent {
    /// `OSC 133;A` — prompt about to draw.
    PromptShown,
    /// `OSC 7` — working directory changed.
    CwdChanged { cwd: String },
    /// `OSC 133;C` — command execution began.
    /// `cmd` is `Some("")` for a leading-space command and `None` when no `OSC 9133` was received.
    CommandStarted {
        cmd: Option<String>,
        cwd: Option<String>,
        at: f64,
    },
    /// `OSC 133;D` — open command completed.
    CommandEnded {
        exit_code: Option<i32>,
        at: f64,
        output: CapturedOutput,
    },
}

/// Captured command output with escape sequences stripped, kept as head + tail bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedOutput {
    pub text: String,
    pub total_bytes: usize,
    pub truncated: bool,
    pub head_bytes: usize,
    pub tail_bytes: usize,
}

impl CapturedOutput {
    pub fn empty() -> Self {
        Self {
            text: String::new(),
            total_bytes: 0,
            truncated: false,
            head_bytes: DEFAULT_HEAD_BYTES,
            tail_bytes: DEFAULT_TAIL_BYTES,
        }
    }

    pub fn skipped_bytes(&self) -> usize {
        if self.truncated {
            self.total_bytes
                .saturating_sub(self.head_bytes + self.tail_bytes)
        } else {
            0
        }
    }

    /// Splits a total byte cap 1:3 between head and tail (e.g. 32 KB -> 8 KB + 24 KB).
    pub fn caps(total_bytes: usize) -> (usize, usize) {
        let head = total_bytes / 4;
        (head, total_bytes - head)
    }

    pub fn caps_kb(limit_kb: usize) -> (usize, usize) {
        Self::caps(limit_kb * 1024)
    }
}

/// Accumulates stripped output bytes into a bounded head + tail buffer.
#[derive(Debug, Clone)]
pub struct OutputCapture {
    head_limit: usize,
    tail_limit: usize,
    head: Vec<u8>,
    tail: Vec<u8>,
    total_bytes: usize,
}

impl OutputCapture {
    pub fn new(head_bytes: usize, tail_bytes: usize) -> Self {
        Self {
            head_limit: head_bytes,
            tail_limit: tail_bytes,
            head: Vec::new(),
            tail: Vec::new(),
            total_bytes: 0,
        }
    }

    pub fn append(&mut self, byte: u8) {
        self.total_bytes += 1;
        if self.head.len() < self.head_limit {
            self.head.push(byte);
            return;
        }
        if self.tail_limit == 0 {
            return;
        }
        self.tail.push(byte);
        if self.tail.len() >= self.tail_limit * 2 {
            let drain_count = self.tail.len() - self.tail_limit;
            self.tail.drain(..drain_count);
        }
    }

    pub fn append_slice(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.append(b);
        }
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn is_truncated(&self) -> bool {
        self.total_bytes > self.head_limit + self.tail_limit
    }

    pub fn finish(self) -> CapturedOutput {
        let truncated = self.is_truncated();
        let mut head_part = self.head;
        let mut tail_part = if self.tail.len() > self.tail_limit {
            self.tail[self.tail.len() - self.tail_limit..].to_vec()
        } else {
            self.tail
        };

        if truncated {
            head_part = trim_incomplete_trailing_scalar(head_part);
            tail_part = trim_leading_continuation_bytes(tail_part);
        }

        head_part.extend_from_slice(&tail_part);
        let text = String::from_utf8_lossy(&head_part).into_owned();

        CapturedOutput {
            text,
            total_bytes: self.total_bytes,
            truncated,
            head_bytes: self.head_limit,
            tail_bytes: self.tail_limit,
        }
    }
}

fn trim_leading_continuation_bytes(bytes: Vec<u8>) -> Vec<u8> {
    let mut start = 0usize;
    while start < bytes.len() && start < 3 && (bytes[start] & 0xC0) == 0x80 {
        start += 1;
    }
    if start == 0 {
        bytes
    } else {
        bytes[start..].to_vec()
    }
}

fn trim_incomplete_trailing_scalar(mut bytes: Vec<u8>) -> Vec<u8> {
    if bytes.is_empty() {
        return bytes;
    }
    let mut idx = bytes.len();
    let mut continuation = 0usize;
    while idx > 0 && continuation < 4 && (bytes[idx - 1] & 0xC0) == 0x80 {
        idx -= 1;
        continuation += 1;
    }
    if idx == 0 {
        return bytes;
    }
    let lead_idx = idx - 1;
    let lead = bytes[lead_idx];
    let needed = match lead {
        0xC0..=0xDF => 1,
        0xE0..=0xEF => 2,
        0xF0..=0xF7 => 3,
        _ => return bytes,
    };
    if continuation < needed {
        bytes.truncate(lead_idx);
    }
    bytes
}
