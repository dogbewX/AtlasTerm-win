//! About AtlasTerm modal (Help menu and Settings ▸ General).

use crate::eula::{Acknowledgement, ACKNOWLEDGEMENTS, EULA_TEXT};
use crate::ui_kit::{ScrollState, TextKey};
use crate::{APP_NAME, VERSION};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AboutOutcome {
    Close,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AboutModal {
    scroll: ScrollState,
}

impl AboutModal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn app_name(&self) -> &'static str {
        APP_NAME
    }

    pub fn version(&self) -> &'static str {
        VERSION
    }

    /// `AtlasTerm 0.x.y`.
    pub fn heading(&self) -> String {
        format!("{APP_NAME} {VERSION}")
    }

    pub fn eula_text(&self) -> &'static str {
        EULA_TEXT
    }

    pub fn acknowledgements(&self) -> &'static [Acknowledgement] {
        ACKNOWLEDGEMENTS
    }

    /// One line per credit: `windows-rs — MIT/Apache-2.0`.
    pub fn acknowledgement_lines(&self) -> Vec<String> {
        ACKNOWLEDGEMENTS
            .iter()
            .map(|a| format!("{} — {}", a.name, a.licence))
            .collect()
    }

    pub fn scroll_mut(&mut self) -> &mut ScrollState {
        &mut self.scroll
    }

    /// Enter and Esc both close.
    pub fn key(&self, key: TextKey) -> Option<AboutOutcome> {
        match key {
            TextKey::Enter | TextKey::Escape => Some(AboutOutcome::Close),
            _ => None,
        }
    }
}
