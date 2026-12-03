//! Byte-at-a-time ANSI / VT escape-sequence skipper shared by `CommandLogParser`.

/// Longest OSC payload retained before being dropped to bound memory.
pub const MAX_OSC_BYTES: usize = 1 << 20;

/// Result of feeding one byte into [`AnsiStripper`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StripOutput {
    Text(u8),
    Skipped,
    Osc(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EscapeState {
    None,
    Start,        // after ESC
    Csi,          // ESC [ ... final byte 0x40..=0x7E
    Ss3,          // ESC O x
    String,       // ESC ] / P / ^ / _ ... BEL or ESC \
    StringEscape, // ESC inside a string sequence
}

/// Stateful byte-at-a-time escape sequence skipper with optional OSC payload capture.
#[derive(Debug, Clone)]
pub struct AnsiStripper {
    captures_osc: bool,
    escape: EscapeState,
    in_osc: bool,
    osc_buffer: Vec<u8>,
    osc_overflow: bool,
}

impl AnsiStripper {
    pub fn new(captures_osc: bool) -> Self {
        Self {
            captures_osc,
            escape: EscapeState::None,
            in_osc: false,
            osc_buffer: Vec::new(),
            osc_overflow: false,
        }
    }

    pub fn is_in_escape(&self) -> bool {
        self.escape != EscapeState::None
    }

    pub fn consume(&mut self, byte: u8) -> StripOutput {
        match self.escape {
            EscapeState::Start => {
                match byte {
                    b'[' => self.escape = EscapeState::Csi,
                    b'O' => self.escape = EscapeState::Ss3,
                    b']' => {
                        self.escape = EscapeState::String;
                        self.begin_string(true);
                    }
                    b'P' | b'^' | b'_' => {
                        self.escape = EscapeState::String;
                        self.begin_string(false);
                    }
                    _ => self.escape = EscapeState::None,
                }
                StripOutput::Skipped
            }
            EscapeState::Csi => {
                if (0x40..=0x7E).contains(&byte) {
                    self.escape = EscapeState::None;
                }
                StripOutput::Skipped
            }
            EscapeState::Ss3 => {
                self.escape = EscapeState::None;
                StripOutput::Skipped
            }
            EscapeState::String => {
                if byte == 0x07 {
                    self.escape = EscapeState::None;
                    self.end_string()
                } else if byte == 0x1B {
                    self.escape = EscapeState::StringEscape;
                    StripOutput::Skipped
                } else {
                    self.append_osc(byte);
                    StripOutput::Skipped
                }
            }
            EscapeState::StringEscape => {
                if byte == b'\\' {
                    self.escape = EscapeState::None;
                    self.end_string()
                } else {
                    self.escape = EscapeState::String;
                    StripOutput::Skipped
                }
            }
            EscapeState::None => {
                if byte == 0x1B {
                    self.escape = EscapeState::Start;
                    StripOutput::Skipped
                } else {
                    StripOutput::Text(byte)
                }
            }
        }
    }

    pub fn strip(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        for &b in bytes {
            if let StripOutput::Text(ch) = self.consume(b) {
                out.push(ch);
            }
        }
        out
    }

    pub fn strip_all(bytes: &[u8]) -> Vec<u8> {
        let mut stripper = Self::new(false);
        stripper.strip(bytes)
    }

    fn begin_string(&mut self, osc: bool) {
        self.in_osc = osc && self.captures_osc;
        self.osc_buffer.clear();
        self.osc_overflow = false;
    }

    fn append_osc(&mut self, byte: u8) {
        if !self.in_osc || self.osc_overflow {
            return;
        }
        if self.osc_buffer.len() >= MAX_OSC_BYTES {
            self.osc_overflow = true;
            self.osc_buffer.clear();
        } else {
            self.osc_buffer.push(byte);
        }
    }

    fn end_string(&mut self) -> StripOutput {
        let emit = self.in_osc && !self.osc_overflow;
        let payload = if emit {
            std::mem::take(&mut self.osc_buffer)
        } else {
            self.osc_buffer.clear();
            Vec::new()
        };
        self.in_osc = false;
        self.osc_overflow = false;
        if emit {
            StripOutput::Osc(payload)
        } else {
            StripOutput::Skipped
        }
    }
}
