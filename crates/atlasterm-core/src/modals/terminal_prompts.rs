//! Terminal safety prompts (Multiline Paste, OSC 52 clipboard write, Update Available) and the
//! FIFO queue that shows them one at a time while holding input to the prompting pane.

use std::collections::VecDeque;

use super::update_prompt::UpdatePrompt;
use super::ConfigSink;
use crate::config::AppClipboardWrite;
use crate::ui_kit::TextKey;

/// Lines in a paste (`a\nb\n` is 2 lines; CRLF counts once).
pub fn paste_line_count(text: &str) -> usize {
    text.lines().count()
}

/// True when `mouse.warn_on_multiline_paste` is on and the paste spans more than one line.
pub fn needs_paste_confirmation(text: &str, warn_on_multiline_paste: bool) -> bool {
    warn_on_multiline_paste && paste_line_count(text) > 1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultilinePasteButton {
    Paste,
    PasteAsOneLine,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MultilinePasteOutcome {
    /// Send this text to the pane.
    Paste(String),
    /// Send the lines joined by single spaces.
    PasteAsOneLine(String),
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultilinePastePrompt {
    pane_id: String,
    text: String,
    dont_ask_again: bool,
}

impl MultilinePastePrompt {
    pub fn new(pane_id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            pane_id: pane_id.into(),
            text: text.into(),
            dont_ask_again: false,
        }
    }

    pub fn pane_id(&self) -> &str {
        &self.pane_id
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn line_count(&self) -> usize {
        paste_line_count(&self.text)
    }

    /// `Paste N lines?`
    pub fn title(&self) -> String {
        format!("Paste {} lines?", self.line_count())
    }

    pub fn dont_ask_again(&self) -> bool {
        self.dont_ask_again
    }

    pub fn set_dont_ask_again(&mut self, on: bool) {
        self.dont_ask_again = on;
    }

    /// The paste flattened to one line.
    pub fn one_line(&self) -> String {
        self.text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// With *Don't ask again* checked, Paste and Paste as one line set
    /// `mouse.warn_on_multiline_paste = false`. Cancel never writes.
    pub fn click(
        &self,
        button: MultilinePasteButton,
        config: &dyn ConfigSink,
    ) -> Result<MultilinePasteOutcome, String> {
        let outcome = match button {
            MultilinePasteButton::Paste => MultilinePasteOutcome::Paste(self.text.clone()),
            MultilinePasteButton::PasteAsOneLine => {
                MultilinePasteOutcome::PasteAsOneLine(self.one_line())
            }
            MultilinePasteButton::Cancel => return Ok(MultilinePasteOutcome::Cancel),
        };
        if self.dont_ask_again {
            config.update_config(&mut |cfg| cfg.mouse.warn_on_multiline_paste = false)?;
        }
        Ok(outcome)
    }

    /// Enter pastes, Esc cancels.
    pub fn key(
        &self,
        key: TextKey,
        config: &dyn ConfigSink,
    ) -> Result<Option<MultilinePasteOutcome>, String> {
        let button = match key {
            TextKey::Enter => MultilinePasteButton::Paste,
            TextKey::Escape => MultilinePasteButton::Cancel,
            _ => return Ok(None),
        };
        self.click(button, config).map(Some)
    }
}

/// What to do with an OSC 52 clipboard write under the current policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Osc52Decision {
    Allow,
    Deny,
    Ask,
}

pub fn osc52_decision(policy: AppClipboardWrite) -> Osc52Decision {
    match policy {
        AppClipboardWrite::Ask => Osc52Decision::Ask,
        AppClipboardWrite::Always => Osc52Decision::Allow,
        AppClipboardWrite::Never => Osc52Decision::Deny,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Osc52Button {
    Allow,
    Always,
    Never,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Osc52Outcome {
    /// Write this text to the clipboard.
    Write(String),
    /// Drop the write.
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Osc52Prompt {
    pane_id: String,
    text: String,
}

impl Osc52Prompt {
    pub fn new(pane_id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            pane_id: pane_id.into(),
            text: text.into(),
        }
    }

    pub fn pane_id(&self) -> &str {
        &self.pane_id
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn title(&self) -> &'static str {
        "Allow this program to write to the clipboard?"
    }

    /// Allow writes once; Always and Never persist `mouse.allow_app_clipboard_write`.
    pub fn click(
        &self,
        button: Osc52Button,
        config: &dyn ConfigSink,
    ) -> Result<Osc52Outcome, String> {
        match button {
            Osc52Button::Allow => Ok(Osc52Outcome::Write(self.text.clone())),
            Osc52Button::Always => {
                config.update_config(&mut |cfg| {
                    cfg.mouse.allow_app_clipboard_write = AppClipboardWrite::Always
                })?;
                Ok(Osc52Outcome::Write(self.text.clone()))
            }
            Osc52Button::Never => {
                config.update_config(&mut |cfg| {
                    cfg.mouse.allow_app_clipboard_write = AppClipboardWrite::Never
                })?;
                Ok(Osc52Outcome::Deny)
            }
        }
    }

    /// Enter allows once; Esc denies once without persisting.
    pub fn key(
        &self,
        key: TextKey,
        config: &dyn ConfigSink,
    ) -> Result<Option<Osc52Outcome>, String> {
        match key {
            TextKey::Enter => self.click(Osc52Button::Allow, config).map(Some),
            TextKey::Escape => Ok(Some(Osc52Outcome::Deny)),
            _ => Ok(None),
        }
    }
}

/// Any prompt the queue can hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalPrompt {
    MultilinePaste(MultilinePastePrompt),
    Osc52(Osc52Prompt),
    Update(UpdatePrompt),
}

impl TerminalPrompt {
    /// The pane whose input is held while this prompt is open (`None` for Update).
    pub fn pane_id(&self) -> Option<&str> {
        match self {
            Self::MultilinePaste(p) => Some(p.pane_id()),
            Self::Osc52(p) => Some(p.pane_id()),
            Self::Update(_) => None,
        }
    }
}

/// Input held for a pane: `(pane_id, bytes)`.
pub type HeldInput = (String, Vec<u8>);

/// FIFO prompt queue. Only the front prompt is open; input to its pane is buffered until it
/// resolves.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PromptQueue {
    prompts: VecDeque<TerminalPrompt>,
    held: Vec<HeldInput>,
}

impl PromptQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, prompt: TerminalPrompt) {
        self.prompts.push_back(prompt);
    }

    pub fn len(&self) -> usize {
        self.prompts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.prompts.is_empty()
    }

    /// The open prompt.
    pub fn current(&self) -> Option<&TerminalPrompt> {
        self.prompts.front()
    }

    pub fn current_mut(&mut self) -> Option<&mut TerminalPrompt> {
        self.prompts.front_mut()
    }

    /// True while the open prompt belongs to `pane_id`.
    pub fn is_input_held(&self, pane_id: &str) -> bool {
        self.current().and_then(TerminalPrompt::pane_id) == Some(pane_id)
    }

    /// Returns the bytes to write now, or buffers them (`None`) while the pane is held.
    pub fn route_input(&mut self, pane_id: &str, bytes: &[u8]) -> Option<Vec<u8>> {
        if !self.is_input_held(pane_id) {
            return Some(bytes.to_vec());
        }
        match self.held.iter_mut().find(|(id, _)| id == pane_id) {
            Some((_, buf)) => buf.extend_from_slice(bytes),
            None => self.held.push((pane_id.to_string(), bytes.to_vec())),
        }
        None
    }

    /// Closes the open prompt and returns it with any held input that is now released
    /// (`(pane_id, bytes)` pairs, in arrival order). The next prompt, if any, opens.
    pub fn resolve_current(&mut self) -> Option<(TerminalPrompt, Vec<HeldInput>)> {
        let prompt = self.prompts.pop_front()?;
        let still_held = self
            .current()
            .and_then(TerminalPrompt::pane_id)
            .map(str::to_string);
        let (keep, released): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|(id, _)| still_held.as_deref() == Some(id.as_str()));
        self.held = keep;
        Some((prompt, released))
    }

    /// Drops every prompt for a closed pane (and its held input).
    pub fn remove_pane(&mut self, pane_id: &str) {
        self.prompts.retain(|p| p.pane_id() != Some(pane_id));
        self.held.retain(|(id, _)| id != pane_id);
    }
}
