//! First-run Atlas Suite EULA gate. While it shows, no `PaneHost` or ConPTY is spawned.

use super::{ConfigSink, FocusRing};
use crate::eula::{ensure_spawn_allowed, launch_phase, LaunchPhase, EULA_TEXT, EULA_VERSION};
use crate::ui_kit::{KeyModifiers, ScrollState, TextKey};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LicenseGateButton {
    Agree,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LicenseGateOutcome {
    /// `eula_accepted_version` was saved; continue to the next launch phase.
    Accepted,
    /// Post `PostQuitMessage(0)` without spawning anything.
    Quit,
}

const BUTTONS: [LicenseGateButton; 2] = [LicenseGateButton::Agree, LicenseGateButton::Quit];

/// Blocking license gate. Esc never dismisses it.
#[derive(Debug, Clone, PartialEq)]
pub struct LicenseGate {
    accepted: bool,
    scroll: ScrollState,
    focus: FocusRing,
}

impl Default for LicenseGate {
    fn default() -> Self {
        Self::new()
    }
}

impl LicenseGate {
    pub fn new() -> Self {
        Self {
            accepted: false,
            scroll: ScrollState::default(),
            focus: FocusRing::new(BUTTONS.len(), 0),
        }
    }

    /// Whether the gate must show for this launch.
    pub fn is_required(eula_ok: bool) -> bool {
        launch_phase(eula_ok, false) == LaunchPhase::Eula
    }

    pub fn text(&self) -> &'static str {
        EULA_TEXT
    }

    pub fn title(&self) -> &'static str {
        "Atlas Suite License Agreement"
    }

    pub fn buttons(&self) -> &'static [LicenseGateButton] {
        &BUTTONS
    }

    pub fn focused(&self) -> LicenseGateButton {
        BUTTONS[self.focus.index()]
    }

    pub fn scroll(&self) -> &ScrollState {
        &self.scroll
    }

    /// The full EULA text scrolls; the painter sets the extent from the laid-out text height.
    pub fn scroll_mut(&mut self) -> &mut ScrollState {
        &mut self.scroll
    }

    pub fn is_accepted(&self) -> bool {
        self.accepted
    }

    /// `Err` until Agree succeeds.
    pub fn spawn_allowed(&self) -> Result<(), String> {
        ensure_spawn_allowed(self.accepted)
    }

    /// The phase to show after Agree.
    pub fn next_phase(&self, needs_folder_prompt: bool) -> LaunchPhase {
        launch_phase(self.accepted, needs_folder_prompt)
    }

    /// Agree writes `eula_accepted_version = EULA_VERSION`; Quit writes nothing.
    pub fn click(
        &mut self,
        button: LicenseGateButton,
        config: &dyn ConfigSink,
    ) -> Result<LicenseGateOutcome, String> {
        match button {
            LicenseGateButton::Agree => {
                config.update_config(&mut |cfg| {
                    cfg.eula_accepted_version = cfg.eula_accepted_version.max(EULA_VERSION)
                })?;
                self.accepted = true;
                Ok(LicenseGateOutcome::Accepted)
            }
            LicenseGateButton::Quit => Ok(LicenseGateOutcome::Quit),
        }
    }

    /// Tab cycles Agree/Quit, Enter or Space activates the focused button, Up/Down scroll.
    /// Esc is ignored. `Ok(None)` means the gate stays open.
    pub fn key(
        &mut self,
        key: TextKey,
        mods: KeyModifiers,
        config: &dyn ConfigSink,
    ) -> Result<Option<LicenseGateOutcome>, String> {
        match key {
            TextKey::Tab => {
                self.focus.tab(mods);
                Ok(None)
            }
            TextKey::Enter | TextKey::Char(' ') => self.click(self.focused(), config).map(Some),
            TextKey::Up => {
                self.scroll.scroll_by(-40.0);
                Ok(None)
            }
            TextKey::Down => {
                self.scroll.scroll_by(40.0);
                Ok(None)
            }
            TextKey::Home => {
                self.scroll.scroll_to(0.0);
                Ok(None)
            }
            TextKey::End => {
                let max = self.scroll.max_offset();
                self.scroll.scroll_to(max);
                Ok(None)
            }
            _ => Ok(None),
        }
    }
}
