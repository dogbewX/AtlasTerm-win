//! Update Available prompt: Download / Later / Skip This Version.

use super::ModalKey;
use crate::config::AppConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateIntent {
    Download,
    Later,
    SkipThisVersion,
    Key(ModalKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    None,
    Download,
    Later,
    SkipVersion(String),
}

impl UpdateOutcome {
    pub fn apply_to(&self, cfg: &mut AppConfig) {
        if let UpdateOutcome::SkipVersion(version) = self {
            cfg.update_skipped_version = Some(version.clone());
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdatePrompt {
    version: String,
}

impl UpdatePrompt {
    pub fn new(version: impl Into<String>) -> Self {
        Self {
            version: version.into(),
        }
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn title(&self) -> String {
        format!("AtlasTerm {} is available", self.version)
    }

    pub fn handle(&mut self, intent: UpdateIntent) -> UpdateOutcome {
        match intent {
            UpdateIntent::Download | UpdateIntent::Key(ModalKey::Enter) => UpdateOutcome::Download,
            UpdateIntent::Later | UpdateIntent::Key(ModalKey::Escape) => UpdateOutcome::Later,
            UpdateIntent::SkipThisVersion => UpdateOutcome::SkipVersion(self.version.clone()),
            UpdateIntent::Key(_) => UpdateOutcome::None,
        }
    }
}
