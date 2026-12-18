//! Update Available prompt: Download / Later / Skip This Version.

use super::ConfigSink;
use crate::ui_kit::TextKey;
use crate::update::checker::UpdateInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatePromptButton {
    Download,
    Later,
    SkipThisVersion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdatePromptOutcome {
    /// Open this (policy-checked) URL in the browser.
    Download {
        url: String,
    },
    Later,
    /// `update_skipped_version` was saved.
    Skipped {
        version: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdatePrompt {
    info: UpdateInfo,
}

impl UpdatePrompt {
    pub fn new(info: UpdateInfo) -> Self {
        Self { info }
    }

    pub fn info(&self) -> &UpdateInfo {
        &self.info
    }

    pub fn title(&self) -> &'static str {
        "Update Available"
    }

    /// `AtlasTerm 1.2.0 is available (you have 1.1.0).`
    pub fn message(&self) -> String {
        format!(
            "{} {} is available (you have {}).",
            crate::APP_NAME,
            self.info.version,
            self.info.current
        )
    }

    /// Skip This Version persists `update_skipped_version`; the others write nothing.
    pub fn click(
        &self,
        button: UpdatePromptButton,
        config: &dyn ConfigSink,
    ) -> Result<UpdatePromptOutcome, String> {
        Ok(match button {
            UpdatePromptButton::Download => UpdatePromptOutcome::Download {
                url: self.info.download_url.clone(),
            },
            UpdatePromptButton::Later => UpdatePromptOutcome::Later,
            UpdatePromptButton::SkipThisVersion => {
                let version = self.info.version.clone();
                config
                    .update_config(&mut |cfg| cfg.update_skipped_version = Some(version.clone()))?;
                UpdatePromptOutcome::Skipped {
                    version: self.info.version.clone(),
                }
            }
        })
    }

    /// Enter downloads, Esc is Later.
    pub fn key(
        &self,
        key: TextKey,
        config: &dyn ConfigSink,
    ) -> Result<Option<UpdatePromptOutcome>, String> {
        let button = match key {
            TextKey::Enter => UpdatePromptButton::Download,
            TextKey::Escape => UpdatePromptButton::Later,
            _ => return Ok(None),
        };
        self.click(button, config).map(Some)
    }
}
