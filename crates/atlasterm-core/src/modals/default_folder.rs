//! First-run DefaultFolderModal ("Choose the folder AtlasTerm starts in").

use super::ModalKey;
use crate::config::AppConfig;

pub const DEFAULT_FOLDER_TITLE: &str = "Choose the folder AtlasTerm starts in";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultFolderIntent {
    /// **Choose…**: the shell answers `RequestPick` with `shell_ui::pick_folder(Some(hwnd), ..)`.
    Choose,
    /// Picker result; `None` when the user cancelled it.
    Picked(Option<String>),
    /// **Use Home** (`%USERPROFILE%`).
    UseHome,
    Key(ModalKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultFolderOutcome {
    None,
    RequestPick,
    Set(String),
}

impl DefaultFolderOutcome {
    pub fn apply_to(&self, cfg: &mut AppConfig) {
        if let DefaultFolderOutcome::Set(path) = self {
            cfg.default_folder = Some(path.clone());
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultFolderModal {
    home: String,
}

impl DefaultFolderModal {
    pub fn new(home: impl Into<String>) -> Self {
        Self { home: home.into() }
    }

    pub fn title(&self) -> &'static str {
        DEFAULT_FOLDER_TITLE
    }

    pub fn home(&self) -> &str {
        &self.home
    }

    pub fn handle(&mut self, intent: DefaultFolderIntent) -> DefaultFolderOutcome {
        match intent {
            DefaultFolderIntent::Choose => DefaultFolderOutcome::RequestPick,
            DefaultFolderIntent::Picked(Some(path)) if !path.trim().is_empty() => {
                DefaultFolderOutcome::Set(path)
            }
            DefaultFolderIntent::Picked(_) => DefaultFolderOutcome::None,
            DefaultFolderIntent::UseHome => DefaultFolderOutcome::Set(self.home.clone()),
            // The folder must be resolved; Esc/Enter do not pick for the user.
            DefaultFolderIntent::Key(_) => DefaultFolderOutcome::None,
        }
    }
}
