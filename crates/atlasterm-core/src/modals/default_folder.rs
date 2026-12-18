//! First-launch "Choose the folder AtlasTerm starts in" modal.

use super::{ConfigSink, FocusRing, FolderPicker};
use crate::ui_kit::{KeyModifiers, TextKey};

pub const DEFAULT_FOLDER_TITLE: &str = "Choose the folder AtlasTerm starts in";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultFolderButton {
    Choose,
    UseHome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultFolderOutcome {
    /// `default_folder` was saved as this path.
    Saved(String),
}

const BUTTONS: [DefaultFolderButton; 2] =
    [DefaultFolderButton::Choose, DefaultFolderButton::UseHome];

/// Must resolve (Choose… or Use Home) before the Integration Offer shows. Esc is ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultFolderModal {
    home: String,
    focus: FocusRing,
}

impl DefaultFolderModal {
    /// `home` is `%USERPROFILE%`.
    pub fn new(home: impl Into<String>) -> Self {
        Self {
            home: home.into(),
            focus: FocusRing::new(BUTTONS.len(), 0),
        }
    }

    pub fn title(&self) -> &'static str {
        DEFAULT_FOLDER_TITLE
    }

    pub fn home(&self) -> &str {
        &self.home
    }

    pub fn buttons(&self) -> &'static [DefaultFolderButton] {
        &BUTTONS
    }

    pub fn focused(&self) -> DefaultFolderButton {
        BUTTONS[self.focus.index()]
    }

    /// Choose… opens the picker (cancel keeps the modal open, `Ok(None)`); Use Home saves
    /// `%USERPROFILE%`. Both persist `default_folder`.
    pub fn click(
        &mut self,
        button: DefaultFolderButton,
        picker: &dyn FolderPicker,
        config: &dyn ConfigSink,
    ) -> Result<Option<DefaultFolderOutcome>, String> {
        let folder = match button {
            DefaultFolderButton::Choose => match picker.pick_folder(Some(&self.home)) {
                Some(path) if !path.trim().is_empty() => path,
                _ => return Ok(None),
            },
            DefaultFolderButton::UseHome => self.home.clone(),
        };
        let saved = folder.clone();
        config.update_config(&mut |cfg| cfg.default_folder = Some(saved.clone()))?;
        Ok(Some(DefaultFolderOutcome::Saved(folder)))
    }

    /// Tab cycles, Enter/Space activates the focused button, Esc is ignored.
    pub fn key(
        &mut self,
        key: TextKey,
        mods: KeyModifiers,
        picker: &dyn FolderPicker,
        config: &dyn ConfigSink,
    ) -> Result<Option<DefaultFolderOutcome>, String> {
        match key {
            TextKey::Tab => {
                self.focus.tab(mods);
                Ok(None)
            }
            TextKey::Enter | TextKey::Char(' ') => self.click(self.focused(), picker, config),
            _ => Ok(None),
        }
    }
}
