//! First-run IntegrationOfferModal ("Resume agent sessions later").

use super::ModalKey;
use crate::config::AppConfig;
use crate::integrations::installer::IntegrationStatus;

pub const INTEGRATION_OFFER_TITLE: &str = "Resume agent sessions later";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferRow {
    pub kind: String,
    pub config_path: Option<String>,
    pub checked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationOfferIntent {
    Toggle(usize),
    Install,
    NotNow,
    Key(ModalKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntegrationOfferOutcome {
    None,
    /// Run the installer for `kinds`; every listed kind is recorded as offered.
    Install {
        kinds: Vec<String>,
        offered: Vec<String>,
    },
    /// Record every listed kind as offered without installing.
    NotNow {
        offered: Vec<String>,
    },
}

impl IntegrationOfferOutcome {
    /// Kinds that must be added to `offered_integrations` (empty for `None`).
    pub fn offered(&self) -> &[String] {
        match self {
            IntegrationOfferOutcome::None => &[],
            IntegrationOfferOutcome::Install { offered, .. }
            | IntegrationOfferOutcome::NotNow { offered } => offered,
        }
    }

    /// Merge `offered()` into `offered_integrations` without duplicates.
    pub fn apply_to(&self, cfg: &mut AppConfig) {
        for kind in self.offered() {
            if !cfg.offered_integrations.contains(kind) {
                cfg.offered_integrations.push(kind.clone());
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationOfferModal {
    rows: Vec<OfferRow>,
}

impl IntegrationOfferModal {
    /// `pending` is `integrations::offer::pending_offer(..)`; every row starts checked.
    pub fn new(pending: Vec<IntegrationStatus>) -> Self {
        let rows = pending
            .into_iter()
            .map(|s| OfferRow {
                kind: s.kind,
                config_path: s.config_path,
                checked: true,
            })
            .collect();
        Self { rows }
    }

    pub fn title(&self) -> &'static str {
        INTEGRATION_OFFER_TITLE
    }

    pub fn rows(&self) -> &[OfferRow] {
        &self.rows
    }

    fn offered(&self) -> Vec<String> {
        self.rows.iter().map(|r| r.kind.clone()).collect()
    }

    pub fn handle(&mut self, intent: IntegrationOfferIntent) -> IntegrationOfferOutcome {
        match intent {
            IntegrationOfferIntent::Toggle(i) => {
                if let Some(row) = self.rows.get_mut(i) {
                    row.checked = !row.checked;
                }
                IntegrationOfferOutcome::None
            }
            IntegrationOfferIntent::Install | IntegrationOfferIntent::Key(ModalKey::Enter) => {
                IntegrationOfferOutcome::Install {
                    kinds: self
                        .rows
                        .iter()
                        .filter(|r| r.checked)
                        .map(|r| r.kind.clone())
                        .collect(),
                    offered: self.offered(),
                }
            }
            IntegrationOfferIntent::NotNow | IntegrationOfferIntent::Key(ModalKey::Escape) => {
                IntegrationOfferOutcome::NotNow {
                    offered: self.offered(),
                }
            }
            IntegrationOfferIntent::Key(_) => IntegrationOfferOutcome::None,
        }
    }
}
