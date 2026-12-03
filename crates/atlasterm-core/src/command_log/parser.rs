//! Pure OSC 133 / 9133 / 7 stream parser for Windows & POSIX shells (spec 27 §B).

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::command_log::ansi_stripper::{AnsiStripper, StripOutput};
use crate::command_log::types::{
    CapturedOutput, CommandLogEvent, OutputCapture, DEFAULT_HEAD_BYTES, DEFAULT_TAIL_BYTES,
};

#[derive(Debug, Clone)]
struct PendingCommand {
    cmd: String,
    cwd: Option<String>,
}

/// Parses raw PTY byte streams for `OSC 133`, `OSC 9133`, and `OSC 7` marks and
/// captures bounded, ANSI-stripped command output between `133;C` and `133;D`.
///
/// Stays idle (buffers zero output) until the first `133` or `9133` mark is observed.
pub struct CommandLogParser {
    head_bytes: usize,
    tail_bytes: usize,
    is_active: bool,
    is_command_open: bool,
    current_directory: Option<String>,
    pending: Option<PendingCommand>,
    capture: OutputCapture,
    raw_stripper: AnsiStripper,
}

impl CommandLogParser {
    pub fn new(head_bytes: usize, tail_bytes: usize) -> Self {
        Self {
            head_bytes,
            tail_bytes,
            is_active: false,
            is_command_open: false,
            current_directory: None,
            pending: None,
            capture: OutputCapture::new(head_bytes, tail_bytes),
            raw_stripper: AnsiStripper::new(true),
        }
    }

    pub fn with_output_limit(total_bytes: usize) -> Self {
        let (head, tail) = CapturedOutput::caps(total_bytes);
        Self::new(head, tail)
    }

    pub fn is_active(&self) -> bool {
        self.is_active
    }

    pub fn is_command_open(&self) -> bool {
        self.is_command_open
    }

    pub fn current_directory(&self) -> Option<&str> {
        self.current_directory.as_deref()
    }

    /// Feeds raw PTY output bytes using wall-clock timestamps.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<CommandLogEvent> {
        self.feed_at(bytes, unix_now())
    }

    /// Feeds raw PTY output bytes with an explicit timestamp (deterministic for tests).
    pub fn feed_at(&mut self, bytes: &[u8], at: f64) -> Vec<CommandLogEvent> {
        let mut events = Vec::new();
        for &byte in bytes {
            match self.raw_stripper.consume(byte) {
                StripOutput::Text(b) => {
                    if self.is_command_open {
                        self.capture.append(b);
                    }
                }
                StripOutput::Skipped => {}
                StripOutput::Osc(payload) => {
                    let text = String::from_utf8_lossy(&payload);
                    events.extend(self.handle_osc(&text, at));
                }
            }
        }
        events
    }

    /// Handles a single decoded OSC payload (without `ESC ]` / terminator).
    pub fn handle_osc(&mut self, payload: &str, at: f64) -> Vec<CommandLogEvent> {
        if let Some(rest) = payload.strip_prefix("7;") {
            if let Some(path) = Self::path_from_osc7(rest) {
                let changed = self.current_directory.as_deref() != Some(path.as_str());
                self.current_directory = Some(path.clone());
                if changed {
                    return vec![CommandLogEvent::CwdChanged { cwd: path }];
                }
            }
            return Vec::new();
        }

        if let Some(rest) = payload.strip_prefix("9133;") {
            self.is_active = true;
            self.pending = Some(Self::parse_payload(rest));
            return Vec::new();
        }

        if payload != "133" && !payload.starts_with("133;") {
            return Vec::new();
        }

        self.is_active = true;
        let fields: Vec<&str> = payload.split(';').collect();
        if fields.len() < 2 {
            return Vec::new();
        }

        match fields[1] {
            "A" => vec![CommandLogEvent::PromptShown],
            "C" => {
                let mut events = Vec::new();
                if self.is_command_open {
                    events.push(self.close_command(None, at));
                }
                let started = self.pending.take();
                self.is_command_open = true;
                self.capture = OutputCapture::new(self.head_bytes, self.tail_bytes);
                let cmd = started.as_ref().map(|p| p.cmd.clone());
                let cwd = started
                    .and_then(|p| p.cwd)
                    .or_else(|| self.current_directory.clone());
                events.push(CommandLogEvent::CommandStarted { cmd, cwd, at });
                events
            }
            "D" => {
                if !self.is_command_open {
                    return Vec::new();
                }
                let exit_code = fields
                    .get(2)
                    .and_then(|raw| raw.trim().parse::<i32>().ok());
                vec![self.close_command(exit_code, at)]
            }
            _ => Vec::new(),
        }
    }

    fn close_command(&mut self, exit_code: Option<i32>, at: f64) -> CommandLogEvent {
        self.is_command_open = false;
        let capture = std::mem::replace(
            &mut self.capture,
            OutputCapture::new(self.head_bytes, self.tail_bytes),
        );
        CommandLogEvent::CommandEnded {
            exit_code,
            at,
            output: capture.finish(),
        }
    }

    fn parse_payload(text: &str) -> PendingCommand {
        let mut cmd = String::new();
        let mut cwd = None;
        for field in text.split(':').filter(|s| !s.is_empty()) {
            let Some((key, value)) = field.split_once('=') else {
                continue;
            };
            match key {
                "cmd" => {
                    cmd = Self::decode_base64(value).unwrap_or_default();
                }
                "cwd" => {
                    cwd = Self::decode_base64(value)
                        .map(|s| normalize_shell_cwd(&s))
                        .filter(|s| !s.is_empty());
                }
                _ => {}
            }
        }
        PendingCommand { cmd, cwd }
    }

    pub fn decode_base64(value: &str) -> Option<String> {
        let mut clean: String = value
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        if clean.is_empty() {
            return Some(String::new());
        }
        let rem = clean.len() % 4;
        if rem != 0 {
            clean.push_str(&"=".repeat(4 - rem));
        }
        let bytes = BASE64_STANDARD.decode(clean.as_bytes()).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Parses `OSC 7` values (`file://host/C:/Users/Name`, `file://host/c/Users/Name`,
    /// `file://host/home/user`, or bare Windows/POSIX paths) into normalized paths.
    pub fn path_from_osc7(value: &str) -> Option<String> {
        let trimmed = value.trim();
        let raw_path = if let Some(after_scheme) = trimmed.strip_prefix("file://") {
            let slash = after_scheme.find('/')?;
            &after_scheme[slash..]
        } else if trimmed.starts_with('/') || is_windows_drive_path(trimmed) {
            trimmed
        } else {
            return None;
        };

        let decoded = percent_decode(raw_path);
        let normalized = normalize_shell_cwd(&decoded);
        if normalized.is_empty() {
            None
        } else {
            Some(normalized)
        }
    }
}

impl Default for CommandLogParser {
    fn default() -> Self {
        Self::new(DEFAULT_HEAD_BYTES, DEFAULT_TAIL_BYTES)
    }
}

/// Normalizes Windows/MSYS2/URI paths reported by PowerShell or Git Bash.
pub fn normalize_shell_cwd(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    // `/C:/Users/...` from file://host/C:/Users/... -> `C:\Users\...`
    if let Some(rest) = trimmed.strip_prefix('/') {
        if is_windows_drive_path(rest) {
            return format_windows_drive_path(rest);
        }
    }

    // `C:/Users/...` or `C:\Users\...`
    if is_windows_drive_path(trimmed) {
        return format_windows_drive_path(trimmed);
    }

    // Git Bash MSYS2 drive path `/c/Users/...` or `/c` -> `C:\Users\...`
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && (bytes.len() == 2 || bytes[2] == b'/')
    {
        let drive = (bytes[1] as char).to_ascii_uppercase();
        let tail = if bytes.len() > 2 { &trimmed[3..] } else { "" };
        if tail.is_empty() {
            return format!("{drive}:\\");
        }
        return format!("{drive}:\\{}", tail.replace('/', "\\"));
    }

    trimmed.to_string()
}

fn is_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'/' || bytes[2] == b'\\')
}

fn format_windows_drive_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let drive = (bytes[0] as char).to_ascii_uppercase();
    let rest = path[2..].replace('/', "\\");
    if rest.is_empty() {
        format!("{drive}:\\")
    } else if rest.starts_with('\\') {
        format!("{drive}:{rest}")
    } else {
        format!("{drive}:\\{rest}")
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
