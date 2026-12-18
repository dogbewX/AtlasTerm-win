//! About AtlasTerm modal (Help menu and Settings ▸ General).

use super::ModalKey;
use crate::eula::{Acknowledgement, ACKNOWLEDGEMENTS, EULA_TEXT};
use crate::{APP_NAME, VERSION};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AboutIntent {
    Close,
    Key(ModalKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AboutOutcome {
    None,
    Close,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AboutModal;

impl AboutModal {
    pub fn new() -> Self {
        Self
    }

    pub fn app_name(&self) -> &'static str {
        APP_NAME
    }

    pub fn version(&self) -> &'static str {
        VERSION
    }

    pub fn eula_text(&self) -> &'static str {
        EULA_TEXT
    }

    pub fn acknowledgements(&self) -> &'static [Acknowledgement] {
        ACKNOWLEDGEMENTS
    }

    pub fn handle(&mut self, intent: AboutIntent) -> AboutOutcome {
        match intent {
            AboutIntent::Close
            | AboutIntent::Key(ModalKey::Enter)
            | AboutIntent::Key(ModalKey::Escape) => AboutOutcome::Close,
            AboutIntent::Key(_) => AboutOutcome::None,
        }
    }
}
