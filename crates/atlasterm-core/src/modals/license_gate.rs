//! Blocking LicenseGate (Atlas Suite EULA). Shown while `!eula_ok()`; nothing spawns until Agree.

use super::ModalKey;
use crate::config::AppConfig;
use crate::eula::{EULA_TEXT, EULA_VERSION};
use crate::ui_kit::ScrollState;

/// Pixels scrolled per wheel notch in the agreement view.
const WHEEL_STEP: f32 = 48.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LicenseGateIntent {
    Agree,
    Quit,
    /// Esc / close: the gate cannot be dismissed, so this is ignored.
    Cancel,
    Key(ModalKey),
    /// `WM_MOUSEWHEEL` delta over the agreement text.
    Wheel(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LicenseGateOutcome {
    None,
    /// Persist `eula_accepted_version` and advance the launch phase.
    Accept,
    /// `PostQuitMessage(0)` with zero spawns.
    Quit,
}

impl LicenseGateOutcome {
    pub fn apply_to(&self, cfg: &mut AppConfig) {
        if *self == LicenseGateOutcome::Accept {
            cfg.eula_accepted_version = EULA_VERSION;
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LicenseGate {
    scroll: ScrollState,
    accepted: bool,
}

impl LicenseGate {
    /// `viewport` is the visible height of the agreement text area.
    pub fn new(viewport: f32) -> Self {
        Self {
            scroll: ScrollState::new(0.0, viewport),
            accepted: false,
        }
    }

    pub fn text(&self) -> &'static str {
        EULA_TEXT
    }

    pub fn is_accepted(&self) -> bool {
        self.accepted
    }

    pub fn scroll(&self) -> &ScrollState {
        &self.scroll
    }

    /// Measured height of the laid-out agreement text.
    pub fn set_content_height(&mut self, height: f32) {
        let viewport = self.scroll.viewport();
        self.scroll.set_extent(height, viewport);
    }

    pub fn set_viewport(&mut self, viewport: f32) {
        let content = self.scroll.content();
        self.scroll.set_extent(content, viewport);
    }

    pub fn handle(&mut self, intent: LicenseGateIntent) -> LicenseGateOutcome {
        match intent {
            LicenseGateIntent::Agree => {
                self.accepted = true;
                LicenseGateOutcome::Accept
            }
            LicenseGateIntent::Quit => LicenseGateOutcome::Quit,
            LicenseGateIntent::Wheel(delta) => {
                self.scroll.wheel(delta, WHEEL_STEP);
                LicenseGateOutcome::None
            }
            LicenseGateIntent::Cancel | LicenseGateIntent::Key(_) => LicenseGateOutcome::None,
        }
    }
}
