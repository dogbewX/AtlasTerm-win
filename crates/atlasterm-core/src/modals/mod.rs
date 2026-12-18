//! Pure-Rust view models for every modal the main window shows (spec 10 §1).
//!
//! Each modal is a small state machine: the shell forwards intents (keys, button clicks, field
//! edits) to `handle(..)` and gets back an outcome enum (`Accept`, `Quit`, `Create { .. }`,
//! `Cancel`, ...). Outcomes that persist a choice expose `apply_to(&mut AppConfig)`, which the
//! shell runs inside `ConfigStore::update`. Folder pickers, installers and clocks stay outside:
//! a modal asks for them through its outcome (`RequestPick`) or an injected trait (`Clock`).
//! Win32/Direct2D code in `atlasterm-app::modal_layer` only paints these models and forwards input.

use chrono::NaiveDateTime;

pub mod about;
pub mod default_folder;
pub mod integration_offer;
pub mod license_gate;
pub mod new_agent;
pub mod section;
pub mod terminal_prompts;
pub mod update_prompt;
pub mod worktree;

/// Modal-level keys the modal layer forwards after focus/Tab handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalKey {
    Enter,
    Escape,
    Tab,
    BackTab,
}

/// Wall clock (local time) injected into modals that suggest time-based values.
pub trait Clock {
    fn now(&self) -> NaiveDateTime;
}

/// The production [`Clock`]: local wall time. The shell injects it; tests use fixed clocks.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalClock;

impl Clock for LocalClock {
    fn now(&self) -> NaiveDateTime {
        chrono::Local::now().naive_local()
    }
}

/// First-run gates, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstRunStep {
    LicenseGate,
    DefaultFolder,
    IntegrationOffer,
}

/// Orders the first-run modals: EULA, then default folder, then the integration offer. A later
/// gate is held until every earlier one resolves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstRunSequence {
    pending: Vec<FirstRunStep>,
}

impl FirstRunSequence {
    pub fn new(eula_ok: bool, needs_folder_prompt: bool, has_pending_offer: bool) -> Self {
        let mut pending = Vec::new();
        if !eula_ok {
            pending.push(FirstRunStep::LicenseGate);
        }
        if needs_folder_prompt {
            pending.push(FirstRunStep::DefaultFolder);
        }
        if has_pending_offer {
            pending.push(FirstRunStep::IntegrationOffer);
        }
        Self { pending }
    }

    /// The gate currently shown, if any.
    pub fn current(&self) -> Option<FirstRunStep> {
        self.pending.first().copied()
    }

    /// Resolve `step`. Only the current gate can resolve; anything else is ignored.
    pub fn complete(&mut self, step: FirstRunStep) {
        if self.current() == Some(step) {
            self.pending.remove(0);
        }
    }
}
