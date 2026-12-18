//! Terminal safety prompts (Multiline Paste, OSC 52 clipboard write) and the FIFO prompt queue.

use std::collections::VecDeque;

use super::update_prompt::UpdatePrompt;
use super::ModalKey;
use crate::config::{AppClipboardWrite, AppConfig, MousePreferences};

/// Number of lines a paste would send (`\n` and `\r\n` both split).
pub fn paste_line_count(text: &str) -> usize {
    text.lines().count()
}

/// True when pasting `text` must ask first.
pub fn needs_multiline_confirmation(text: &str, mouse: &MousePreferences) -> bool {
    mouse.warn_on_multiline_paste && paste_line_count(text) > 1
}

// ------------------------------------------------------------------ Multiline Paste

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultilinePasteIntent {
    Paste,
    PasteAsOneLine,
    Cancel,
    ToggleDontAskAgain,
    Key(ModalKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MultilinePasteOutcome {
    None,
    Paste { text: String, dont_ask_again: bool },
    PasteAsOneLine { text: String, dont_ask_again: bool },
    Cancel,
}

impl MultilinePasteOutcome {
    /// *Don't ask again* sets `mouse.warn_on_multiline_paste = false`.
    pub fn apply_to(&self, cfg: &mut AppConfig) {
        match self {
            MultilinePasteOutcome::Paste {
                dont_ask_again: true,
                ..
            }
            | MultilinePasteOutcome::PasteAsOneLine {
                dont_ask_again: true,
                ..
            } => cfg.mouse.warn_on_multiline_paste = false,
            _ => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultilinePastePrompt {
    text: String,
    dont_ask_again: bool,
}

impl MultilinePastePrompt {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            dont_ask_again: false,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn line_count(&self) -> usize {
        paste_line_count(&self.text)
    }

    pub fn title(&self) -> String {
        format!("Paste {} lines?", self.line_count())
    }

    pub fn dont_ask_again(&self) -> bool {
        self.dont_ask_again
    }

    fn one_line(&self) -> String {
        self.text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn handle(&mut self, intent: MultilinePasteIntent) -> MultilinePasteOutcome {
        match intent {
            MultilinePasteIntent::Paste | MultilinePasteIntent::Key(ModalKey::Enter) => {
                MultilinePasteOutcome::Paste {
                    text: self.text.clone(),
                    dont_ask_again: self.dont_ask_again,
                }
            }
            MultilinePasteIntent::PasteAsOneLine => MultilinePasteOutcome::PasteAsOneLine {
                text: self.one_line(),
                dont_ask_again: self.dont_ask_again,
            },
            MultilinePasteIntent::Cancel | MultilinePasteIntent::Key(ModalKey::Escape) => {
                MultilinePasteOutcome::Cancel
            }
            MultilinePasteIntent::ToggleDontAskAgain => {
                self.dont_ask_again = !self.dont_ask_again;
                MultilinePasteOutcome::None
            }
            MultilinePasteIntent::Key(_) => MultilinePasteOutcome::None,
        }
    }
}

// ------------------------------------------------------------------ OSC 52

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Osc52Intent {
    Allow,
    Always,
    Never,
    Key(ModalKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Osc52Outcome {
    None,
    /// Allow this write only.
    Allow,
    /// Allow and persist `allow_app_clipboard_write = always`.
    Always,
    /// Deny and persist `allow_app_clipboard_write = never`.
    Never,
    /// Deny this write only (Esc).
    Deny,
}

impl Osc52Outcome {
    pub fn allows_write(&self) -> bool {
        matches!(self, Osc52Outcome::Allow | Osc52Outcome::Always)
    }

    pub fn apply_to(&self, cfg: &mut AppConfig) {
        match self {
            Osc52Outcome::Always => cfg.mouse.allow_app_clipboard_write = AppClipboardWrite::Always,
            Osc52Outcome::Never => cfg.mouse.allow_app_clipboard_write = AppClipboardWrite::Never,
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Osc52Prompt;

impl Osc52Prompt {
    pub fn new() -> Self {
        Self
    }

    pub fn title(&self) -> &'static str {
        "Allow this program to write to the clipboard?"
    }

    pub fn handle(&mut self, intent: Osc52Intent) -> Osc52Outcome {
        match intent {
            Osc52Intent::Allow => Osc52Outcome::Allow,
            Osc52Intent::Always => Osc52Outcome::Always,
            Osc52Intent::Never => Osc52Outcome::Never,
            Osc52Intent::Key(ModalKey::Escape) => Osc52Outcome::Deny,
            Osc52Intent::Key(_) => Osc52Outcome::None,
        }
    }
}

// ------------------------------------------------------------------ FIFO queue

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalPrompt {
    MultilinePaste(MultilinePastePrompt),
    Osc52(Osc52Prompt),
    Update(UpdatePrompt),
}

/// Prompts shown one at a time, oldest first. The open prompt holds input to its pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptQueue {
    items: VecDeque<(Option<String>, TerminalPrompt)>,
}

impl PromptQueue {
    pub fn push(&mut self, pane: Option<&str>, prompt: TerminalPrompt) {
        self.items.push_back((pane.map(str::to_string), prompt));
    }

    pub fn current(&self) -> Option<&TerminalPrompt> {
        self.items.front().map(|(_, p)| p)
    }

    pub fn current_mut(&mut self) -> Option<&mut TerminalPrompt> {
        self.items.front_mut().map(|(_, p)| p)
    }

    pub fn current_pane(&self) -> Option<&str> {
        self.items.front().and_then(|(pane, _)| pane.as_deref())
    }

    /// Remove the open prompt once resolved; the next one opens.
    pub fn pop(&mut self) -> Option<TerminalPrompt> {
        self.items.pop_front().map(|(_, p)| p)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// True while the open prompt belongs to `pane`; keystrokes to it are held.
    pub fn holds_input_for(&self, pane: &str) -> bool {
        self.current_pane() == Some(pane)
    }
}
