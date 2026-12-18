//! First-launch "Resume agent sessions later" Integration Offer modal.

use super::ConfigSink;
use crate::integrations::installer::{IntegrationInstaller, IntegrationStatus};
use crate::ui_kit::TextKey;

pub const INTEGRATION_OFFER_TITLE: &str = "Resume agent sessions later";

/// Installs one kind's hook. Implemented by [`IntegrationInstaller`].
pub trait IntegrationInstall {
    fn install_kind(&self, kind: &str) -> Result<String, String>;
}

impl IntegrationInstall for IntegrationInstaller {
    fn install_kind(&self, kind: &str) -> Result<String, String> {
        self.install(kind).map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferRow {
    pub kind: String,
    pub config_path: Option<String>,
    pub checked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationOfferButton {
    Install,
    NotNow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntegrationOfferOutcome {
    /// Installed the checked kinds; `messages` holds one line per kind (success or error).
    Installed {
        kinds: Vec<String>,
        messages: Vec<String>,
    },
    /// Nothing installed; every listed kind was recorded as offered.
    NotNow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationOfferModal {
    rows: Vec<OfferRow>,
}

impl IntegrationOfferModal {
    /// `pending` comes from `integrations::offer::pending_offer`; every row starts checked.
    pub fn new(pending: &[IntegrationStatus]) -> Self {
        Self {
            rows: pending
                .iter()
                .map(|s| OfferRow {
                    kind: s.kind.clone(),
                    config_path: s.config_path.clone(),
                    checked: true,
                })
                .collect(),
        }
    }

    pub fn title(&self) -> &'static str {
        INTEGRATION_OFFER_TITLE
    }

    pub fn rows(&self) -> &[OfferRow] {
        &self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn toggle(&mut self, kind: &str) {
        if let Some(row) = self.rows.iter_mut().find(|r| r.kind == kind) {
            row.checked = !row.checked;
        }
    }

    pub fn set_checked(&mut self, kind: &str, checked: bool) {
        if let Some(row) = self.rows.iter_mut().find(|r| r.kind == kind) {
            row.checked = checked;
        }
    }

    pub fn checked_kinds(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|r| r.checked)
            .map(|r| r.kind.clone())
            .collect()
    }

    pub fn listed_kinds(&self) -> Vec<String> {
        self.rows.iter().map(|r| r.kind.clone()).collect()
    }

    /// Install runs the installer for checked kinds; Not now installs nothing. Both add every
    /// listed kind to `offered_integrations`, so neither choice re-prompts.
    pub fn click(
        &mut self,
        button: IntegrationOfferButton,
        installer: &dyn IntegrationInstall,
        config: &dyn ConfigSink,
    ) -> Result<IntegrationOfferOutcome, String> {
        let outcome = match button {
            IntegrationOfferButton::Install => {
                let kinds = self.checked_kinds();
                let messages = kinds
                    .iter()
                    .map(|kind| match installer.install_kind(kind) {
                        Ok(message) => message,
                        Err(error) => format!("{kind}: error: {error}"),
                    })
                    .collect();
                IntegrationOfferOutcome::Installed { kinds, messages }
            }
            IntegrationOfferButton::NotNow => IntegrationOfferOutcome::NotNow,
        };
        let listed = self.listed_kinds();
        config.update_config(&mut |cfg| {
            for kind in &listed {
                if !cfg.offered_integrations.contains(kind) {
                    cfg.offered_integrations.push(kind.clone());
                }
            }
        })?;
        Ok(outcome)
    }

    /// Enter installs, Esc is Not now.
    pub fn key(
        &mut self,
        key: TextKey,
        installer: &dyn IntegrationInstall,
        config: &dyn ConfigSink,
    ) -> Result<Option<IntegrationOfferOutcome>, String> {
        let button = match key {
            TextKey::Enter => IntegrationOfferButton::Install,
            TextKey::Escape => IntegrationOfferButton::NotNow,
            _ => return Ok(None),
        };
        self.click(button, installer, config).map(Some)
    }
}
