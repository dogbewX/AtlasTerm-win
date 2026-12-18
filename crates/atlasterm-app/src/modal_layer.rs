//! Modal layer for the main window (spec 10 §1).
//!
//! Every modal is drawn inside the main window on the existing `d2d_painter`: a dim scrim over
//! the whole client area and one centered card. There is no extra HWND per modal. The layer
//! traps focus (Tab / Shift+Tab cycle only the card's controls), routes Enter / Esc / Space,
//! text edits and clicks to the pure-Rust view models in `atlasterm_core::modals`, and returns a
//! [`ModalEffect`] the shell executes through its in-process services.
//!
//! Each open modal is described as a flat list of [`Control`]s ([`ModalLayer::controls`]); the
//! card layout ([`ModalLayer::layout`]) and focus order are computed from that list in pure
//! Rust, so the layer is unit-tested without a window.
//!
//! Order of precedence: the first-run gates and user-opened modals (`modal`) sit above the
//! terminal safety prompts, which queue FIFO in a [`PromptQueue`]. While a prompt for a pane is
//! open, input to that pane is held ([`ModalLayer::holds_input_for`]).

use atlasterm_core::modals::about::{AboutIntent, AboutModal, AboutOutcome};
use atlasterm_core::modals::default_folder::{
    DefaultFolderIntent, DefaultFolderModal, DefaultFolderOutcome,
};
use atlasterm_core::modals::integration_offer::{
    IntegrationOfferIntent, IntegrationOfferModal, IntegrationOfferOutcome,
};
use atlasterm_core::modals::license_gate::{LicenseGate, LicenseGateIntent, LicenseGateOutcome};
use atlasterm_core::modals::new_agent::{
    NewAgentIntent, NewAgentModal, NewAgentOutcome, NewAgentRequest, Placement,
};
use atlasterm_core::modals::section::{
    NewSectionIntent, NewSectionModal, NewSectionOutcome, RemoveSectionIntent,
    RemoveSectionModal, RemoveSectionOutcome, SavedCommandPolicy,
};
use atlasterm_core::modals::terminal_prompts::{
    MultilinePasteIntent, MultilinePasteOutcome, Osc52Intent, Osc52Outcome, PromptQueue,
    TerminalPrompt,
};
use atlasterm_core::modals::update_prompt::{UpdateIntent, UpdateOutcome};
use atlasterm_core::modals::worktree::{
    NewWorktreeIntent, NewWorktreeModal, NewWorktreeOutcome, NewWorktreeRequest,
    RemoveWorktreeIntent, RemoveWorktreeModal, RemoveWorktreeOutcome,
};
use atlasterm_core::modals::ModalKey;
use atlasterm_core::ui_kit::{
    Clipboard, KeyModifiers, Point, Rect, TextInputOutcome, TextInputState, TextKey,
};

/// Card width in DIPs (the license gate is wider so the EULA reads comfortably).
pub const CARD_WIDTH: f32 = 520.0;
pub const GATE_CARD_WIDTH: f32 = 640.0;
const PAD: f32 = 20.0;
const GAP: f32 = 6.0;
const BUTTON_H: f32 = 30.0;
const EULA_VIEWPORT: f32 = 300.0;
const LINE_H: f32 = 16.0;
/// Average chrome glyph width used to wrap text and place the caret (Segoe UI 12 DIPs).
pub const CHAR_W: f32 = 6.6;

/// A modal opened by the shell (first-run gates and user commands).
#[derive(Debug, Clone, PartialEq)]
pub enum Modal {
    LicenseGate(LicenseGate),
    DefaultFolder(DefaultFolderModal),
    IntegrationOffer(IntegrationOfferModal),
    About(AboutModal),
    NewSection(NewSectionModal),
    RemoveSection(RemoveSectionModal),
    NewAgent(NewAgentModal),
    /// `agents` lists the manifest ids the *Launch agent* picker cycles through.
    NewWorktree {
        model: NewWorktreeModal,
        agents: Vec<String>,
    },
    RemoveWorktree(RemoveWorktreeModal),
}

impl Modal {
    /// `true` for the first-run gates, which only Agree/Quit or the step's own
    /// controls may leave.
    pub fn is_first_run(&self) -> bool {
        matches!(
            self,
            Modal::LicenseGate(_) | Modal::DefaultFolder(_) | Modal::IntegrationOffer(_)
        )
    }
}

/// What a control does when clicked or activated with Enter / Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalAction {
    Agree,
    Quit,
    ChooseFolder,
    UseHome,
    ToggleOffer(usize),
    Install,
    NotNow,
    Close,
    UseDefaultFolder,
    Create,
    Cancel,
    /// `None` is *Close them*.
    MoveSessionsTo(Option<usize>),
    SavedMoveToAll,
    SavedDelete,
    Remove,
    NextAgent,
    NextPlacement,
    Launch,
    NextRepo,
    NextLaunchAgent,
    ToggleBootstrap,
    TogglePreview,
    ToggleForce,
    Paste,
    PasteOneLine,
    ToggleDontAsk,
    Allow,
    Always,
    Never,
    Download,
    Later,
    Skip,
}

/// One row of a modal card.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    Title(String),
    /// Muted body text (already wrapped to the card width).
    Text(String),
    /// Monospaced line (paths, commands, plan preview).
    Mono(String),
    /// Scrollable text block (the EULA).
    Scroll(Vec<String>),
    /// Labelled single-line text input; `field` indexes [`ModalLayer::field`].
    Field { label: String, field: usize },
    Check {
        label: String,
        checked: bool,
        action: ModalAction,
    },
    Radio {
        label: String,
        selected: bool,
        action: ModalAction,
    },
    /// Labelled picker; activating it cycles to the next value.
    Choice {
        label: String,
        value: String,
        action: ModalAction,
    },
    Button {
        label: String,
        primary: bool,
        enabled: bool,
        action: ModalAction,
    },
}

impl Control {
    /// Tab stops: inputs, toggles, pickers and enabled buttons.
    pub fn is_focusable(&self) -> bool {
        match self {
            Control::Field { .. }
            | Control::Check { .. }
            | Control::Radio { .. }
            | Control::Choice { .. } => true,
            Control::Button { enabled, .. } => *enabled,
            _ => false,
        }
    }

    pub fn action(&self) -> Option<ModalAction> {
        match self {
            Control::Check { action, .. }
            | Control::Radio { action, .. }
            | Control::Choice { action, .. } => Some(*action),
            Control::Button {
                action, enabled, ..
            } => enabled.then_some(*action),
            _ => None,
        }
    }
}

/// Which modal asked for the folder picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderPurpose {
    DefaultFolder,
    NewSection,
}

/// Result of a terminal safety prompt, with the pane it was raised for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptResult {
    Paste {
        pane: Option<String>,
        outcome: MultilinePasteOutcome,
    },
    Osc52 {
        pane: Option<String>,
        outcome: Osc52Outcome,
    },
    Update(UpdateOutcome),
}

/// What the shell must do after the layer handled an input.
#[derive(Debug, Clone, PartialEq)]
pub enum ModalEffect {
    /// No modal is open: route the input as usual.
    Ignored,
    /// Consumed by the layer (repaint).
    Handled,
    /// LicenseGate *Agree*: write `eula_accepted_version` through `ConfigStore` and advance.
    EulaAccepted,
    /// LicenseGate *Quit*: `PostQuitMessage(0)` with zero spawns.
    Quit,
    /// Show `shell_ui::pick_folder(Some(hwnd), ..)` and answer with [`ModalLayer::folder_picked`].
    PickFolder(FolderPurpose),
    DefaultFolderSet(String),
    Integrations(IntegrationOfferOutcome),
    CreateSection { name: String, folder: String },
    RemoveSection {
        section_id: String,
        move_sessions_to: Option<String>,
        saved_commands: SavedCommandPolicy,
    },
    LaunchAgent(NewAgentRequest),
    CreateWorktree(NewWorktreeRequest),
    RemoveWorktree { path: String, force: bool },
    Prompt(PromptResult),
    /// The modal was dismissed (Cancel / Esc / Close).
    Closed,
}

/// Card geometry for the current modal: the card and one rect per control (same order as
/// [`ModalLayer::controls`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ModalLayout {
    pub card: Rect,
    pub items: Vec<Rect>,
}

/// Wraps `text` to at most `max` characters per line on word boundaries.
pub fn wrap_text(text: &str, max: usize) -> Vec<String> {
    let max = max.max(8);
    let mut out = Vec::new();
    for para in text.lines() {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let needed = line.chars().count() + word.chars().count() + usize::from(!line.is_empty());
            if needed > max && !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        out.push(line);
    }
    out
}

fn placement_label(p: Placement) -> String {
    match p {
        Placement::NewTab => "New tab".to_string(),
        Placement::SplitRight => "Split right".to_string(),
        Placement::Slot(n) => format!("Slot {}", n + 1),
    }
}

fn button(label: &str, primary: bool, enabled: bool, action: ModalAction) -> Control {
    Control::Button {
        label: label.to_string(),
        primary,
        enabled,
        action,
    }
}

fn mods(ctrl: bool, shift: bool, alt: bool) -> KeyModifiers {
    KeyModifiers { ctrl, shift, alt }
}

/// The modal layer state owned by the main window.
#[derive(Debug, Default)]
pub struct ModalLayer {
    modal: Option<Modal>,
    prompts: PromptQueue,
    fields: Vec<TextInputState>,
    focus: usize,
}

impl ModalLayer {
    pub fn new() -> Self {
        Self::default()
    }

    // ------------------------------------------------------------------ state

    /// Opens `modal` (replacing any user modal; prompts stay queued underneath).
    /// A first-run gate (license, default folder, integration offer) is only
    /// replaced by the next first-run step, never by another modal.
    pub fn open(&mut self, modal: Modal) {
        if self.is_first_run() && !modal.is_first_run() {
            return;
        }
        self.fields = match &modal {
            Modal::NewSection(m) => vec![TextInputState::single_line(m.name())],
            Modal::NewAgent(m) => vec![
                TextInputState::single_line(m.label()),
                TextInputState::single_line(m.cwd()),
                TextInputState::single_line(m.prompt()),
            ],
            Modal::NewWorktree { model, .. } => vec![
                TextInputState::single_line(model.branch()),
                TextInputState::single_line(model.base()),
            ],
            _ => Vec::new(),
        };
        self.modal = Some(modal);
        self.reset_focus();
    }

    pub fn close(&mut self) {
        self.modal = None;
        self.fields.clear();
        self.reset_focus();
    }

    pub fn modal(&self) -> Option<&Modal> {
        self.modal.as_ref()
    }

    pub fn modal_mut(&mut self) -> Option<&mut Modal> {
        self.modal.as_mut()
    }

    /// Queues a terminal safety prompt (FIFO) raised for `pane`.
    pub fn push_prompt(&mut self, pane: Option<&str>, prompt: TerminalPrompt) {
        let was_empty = self.prompts.is_empty();
        self.prompts.push(pane, prompt);
        if was_empty && self.modal.is_none() {
            self.reset_focus();
        }
    }

    pub fn prompts(&self) -> &PromptQueue {
        &self.prompts
    }

    /// `true` while any card is shown (the shell routes all input here).
    pub fn is_open(&self) -> bool {
        self.modal.is_some() || !self.prompts.is_empty()
    }

    /// `true` while a first-run gate (license, default folder, integration
    /// offer) is up.
    pub fn is_first_run(&self) -> bool {
        self.modal.as_ref().is_some_and(Modal::is_first_run)
    }

    /// `true` while the license gate is up.
    pub fn is_license_gate(&self) -> bool {
        matches!(self.modal, Some(Modal::LicenseGate(_)))
    }

    /// Input for `pane` is held while its prompt is open.
    pub fn holds_input_for(&self, pane: &str) -> bool {
        self.prompts.holds_input_for(pane)
    }

    pub fn field(&self, index: usize) -> Option<&TextInputState> {
        self.fields.get(index)
    }

    /// Focus index into the focusable controls.
    pub fn focus(&self) -> usize {
        self.focus
    }

    fn showing_prompt(&self) -> bool {
        self.modal.is_none() && !self.prompts.is_empty()
    }

    fn reset_focus(&mut self) {
        let controls = self.controls();
        let stops: Vec<&Control> = controls.iter().filter(|c| c.is_focusable()).collect();
        self.focus = stops
            .iter()
            .position(|c| matches!(c, Control::Field { .. }))
            .or_else(|| {
                stops
                    .iter()
                    .position(|c| matches!(c, Control::Button { primary: true, .. }))
            })
            .unwrap_or(0);
    }

    fn card_width(&self) -> f32 {
        if self.is_license_gate() {
            GATE_CARD_WIDTH
        } else {
            CARD_WIDTH
        }
    }

    fn wrap_chars(&self) -> usize {
        ((self.card_width() - 2.0 * PAD) / CHAR_W) as usize
    }

    // ------------------------------------------------------------------ controls

    /// The rows of the card currently shown (empty when nothing is open).
    pub fn controls(&self) -> Vec<Control> {
        let wrap = self.wrap_chars();
        let text = |s: &str| -> Vec<Control> {
            wrap_text(s, wrap).into_iter().map(Control::Text).collect()
        };
        let mut c: Vec<Control> = Vec::new();
        match &self.modal {
            Some(Modal::LicenseGate(gate)) => {
                c.push(Control::Title("AtlasTerm License Agreement".into()));
                c.extend(text(
                    "Read the Atlas Suite End User License Agreement. Agree to start AtlasTerm.",
                ));
                c.push(Control::Scroll(wrap_text(gate.text(), wrap)));
                c.push(button("Quit", false, true, ModalAction::Quit));
                c.push(button("Agree", true, true, ModalAction::Agree));
            }
            Some(Modal::DefaultFolder(m)) => {
                c.push(Control::Title(m.title().into()));
                c.extend(text(
                    "New sections and sessions start in this folder. Change it later in Settings.",
                ));
                c.push(Control::Mono(m.home().to_string()));
                c.push(button("Choose\u{2026}", false, true, ModalAction::ChooseFolder));
                c.push(button("Use Home", true, true, ModalAction::UseHome));
            }
            Some(Modal::IntegrationOffer(m)) => {
                c.push(Control::Title(m.title().into()));
                c.extend(text(
                    "Install session hooks so AtlasTerm can resume these agents later.",
                ));
                for (i, row) in m.rows().iter().enumerate() {
                    let label = match &row.config_path {
                        Some(path) => format!("{} \u{00B7} {path}", row.kind),
                        None => row.kind.clone(),
                    };
                    c.push(Control::Check {
                        label,
                        checked: row.checked,
                        action: ModalAction::ToggleOffer(i),
                    });
                }
                c.push(button("Not now", false, true, ModalAction::NotNow));
                c.push(button("Install", true, true, ModalAction::Install));
            }
            Some(Modal::About(m)) => {
                c.push(Control::Title(format!("About {}", m.app_name())));
                c.push(Control::Text(format!("Version {}", m.version())));
                c.push(Control::Text("Acknowledgements".into()));
                for ack in m.acknowledgements() {
                    c.push(Control::Mono(format!("{} ({})", ack.name, ack.licence)));
                }
                c.push(Control::Scroll(wrap_text(m.eula_text(), wrap)));
                c.push(button("Close", true, true, ModalAction::Close));
            }
            Some(Modal::NewSection(m)) => {
                c.push(Control::Title("New Section".into()));
                c.push(Control::Field {
                    label: "Name".into(),
                    field: 0,
                });
                let default_label = if m.uses_default_folder() {
                    format!("Use default folder \u{00B7} {}", m.folder())
                } else {
                    "Use default folder".to_string()
                };
                c.push(Control::Radio {
                    label: default_label,
                    selected: m.uses_default_folder(),
                    action: ModalAction::UseDefaultFolder,
                });
                let choose_label = if m.uses_default_folder() {
                    "Choose folder\u{2026}".to_string()
                } else {
                    format!("Choose folder\u{2026} \u{00B7} {}", m.folder())
                };
                c.push(Control::Radio {
                    label: choose_label,
                    selected: !m.uses_default_folder(),
                    action: ModalAction::ChooseFolder,
                });
                c.push(button("Cancel", false, true, ModalAction::Cancel));
                c.push(button("Create", true, m.can_create(), ModalAction::Create));
            }
            Some(Modal::RemoveSection(m)) => {
                c.push(Control::Title("Remove Section".into()));
                let n = m.session_count();
                if n > 0 {
                    c.extend(text(&format!(
                        "This section has {n} session{}.",
                        if n == 1 { "" } else { "s" }
                    )));
                    for (i, target) in m.targets().iter().enumerate() {
                        c.push(Control::Radio {
                            label: format!("Move them to {}", target.name),
                            selected: m.move_target() == Some(target.id.as_str()),
                            action: ModalAction::MoveSessionsTo(Some(i)),
                        });
                    }
                    c.push(Control::Radio {
                        label: "Close them".into(),
                        selected: m.move_target().is_none(),
                        action: ModalAction::MoveSessionsTo(None),
                    });
                }
                if m.shows_saved_command_choice() {
                    let k = m.saved_command_count();
                    c.extend(text(&format!(
                        "{k} saved command{} belong to this section.",
                        if k == 1 { "" } else { "s" }
                    )));
                    let policy = m.saved_command_policy();
                    c.push(Control::Radio {
                        label: "Move to All".into(),
                        selected: policy == SavedCommandPolicy::MoveToAll,
                        action: ModalAction::SavedMoveToAll,
                    });
                    c.push(Control::Radio {
                        label: "Delete with section".into(),
                        selected: policy == SavedCommandPolicy::DeleteWithSection,
                        action: ModalAction::SavedDelete,
                    });
                }
                c.push(button("Cancel", false, true, ModalAction::Cancel));
                c.push(button("Remove", true, true, ModalAction::Remove));
            }
            Some(Modal::NewAgent(m)) => {
                c.push(Control::Title("New Agent".into()));
                c.push(Control::Choice {
                    label: "Agent".into(),
                    value: m.choice_label(m.selected()),
                    action: ModalAction::NextAgent,
                });
                c.push(Control::Field {
                    label: "Label (optional)".into(),
                    field: 0,
                });
                c.push(Control::Choice {
                    label: "Placement".into(),
                    value: placement_label(m.placement()),
                    action: ModalAction::NextPlacement,
                });
                c.push(Control::Field {
                    label: "Working directory".into(),
                    field: 1,
                });
                c.push(Control::Field {
                    label: "Initial prompt (optional)".into(),
                    field: 2,
                });
                c.push(Control::Text("Launch command".into()));
                let preview = m.preview();
                c.push(Control::Mono(if preview.is_empty() {
                    "(default shell)".into()
                } else {
                    preview
                }));
                c.push(button("Cancel", false, true, ModalAction::Cancel));
                c.push(button("Launch", true, true, ModalAction::Launch));
            }
            Some(Modal::NewWorktree { model, .. }) => {
                c.push(Control::Title("New Worktree".into()));
                c.push(Control::Choice {
                    label: "Repository".into(),
                    value: model.repo().unwrap_or("No repository").to_string(),
                    action: ModalAction::NextRepo,
                });
                c.push(Control::Field {
                    label: "Branch".into(),
                    field: 0,
                });
                c.push(Control::Field {
                    label: "Base branch (optional)".into(),
                    field: 1,
                });
                c.push(Control::Choice {
                    label: "Launch agent".into(),
                    value: model.launch_agent().unwrap_or("None").to_string(),
                    action: ModalAction::NextLaunchAgent,
                });
                if model.bootstrap_available() {
                    c.push(Control::Check {
                        label: "Run .atlasterm.yaml bootstrap".into(),
                        checked: model.bootstrap_enabled(),
                        action: ModalAction::ToggleBootstrap,
                    });
                    c.push(Control::Check {
                        label: "Show plan".into(),
                        checked: model.preview_expanded(),
                        action: ModalAction::TogglePreview,
                    });
                    if model.preview_expanded() {
                        c.extend(model.bootstrap_preview().into_iter().map(Control::Mono));
                    }
                }
                c.push(button("Cancel", false, true, ModalAction::Cancel));
                c.push(button("Create", true, model.can_create(), ModalAction::Create));
            }
            Some(Modal::RemoveWorktree(m)) => {
                c.push(Control::Title("Remove Worktree".into()));
                c.push(Control::Mono(m.path().to_string()));
                if let Some(warning) = m.dirty_warning() {
                    c.extend(text(&warning));
                    c.push(Control::Check {
                        label: "Force (discard uncommitted changes)".into(),
                        checked: m.force(),
                        action: ModalAction::ToggleForce,
                    });
                }
                c.push(button("Cancel", false, true, ModalAction::Cancel));
                c.push(button("Remove", true, m.can_remove(), ModalAction::Remove));
            }
            None => match self.prompts.current() {
                Some(TerminalPrompt::MultilinePaste(p)) => {
                    c.push(Control::Title(p.title()));
                    for line in p.text().lines().take(3) {
                        c.push(Control::Mono(line.to_string()));
                    }
                    if p.line_count() > 3 {
                        c.push(Control::Text("\u{2026}".into()));
                    }
                    c.push(Control::Check {
                        label: "Don't ask again".into(),
                        checked: p.dont_ask_again(),
                        action: ModalAction::ToggleDontAsk,
                    });
                    c.push(button("Cancel", false, true, ModalAction::Cancel));
                    c.push(button(
                        "Paste as one line",
                        false,
                        true,
                        ModalAction::PasteOneLine,
                    ));
                    c.push(button("Paste", true, true, ModalAction::Paste));
                }
                Some(TerminalPrompt::Osc52(p)) => {
                    c.push(Control::Title(p.title().into()));
                    c.extend(text(
                        "A program in this pane wants to replace the clipboard contents.",
                    ));
                    c.push(button("Never", false, true, ModalAction::Never));
                    c.push(button("Always", false, true, ModalAction::Always));
                    c.push(button("Allow", true, true, ModalAction::Allow));
                }
                Some(TerminalPrompt::Update(p)) => {
                    c.push(Control::Title(p.title()));
                    c.extend(text("Download the installer from the release page."));
                    c.push(button("Skip This Version", false, true, ModalAction::Skip));
                    c.push(button("Later", false, true, ModalAction::Later));
                    c.push(button("Download", true, true, ModalAction::Download));
                }
                None => {}
            },
        }
        c
    }

    // ------------------------------------------------------------------ layout

    fn button_width(label: &str) -> f32 {
        (label.chars().count() as f32 * 7.0 + 28.0).max(84.0)
    }

    fn row_height(control: &Control) -> f32 {
        match control {
            Control::Title(_) => 28.0,
            Control::Text(_) => 18.0,
            Control::Mono(_) => 18.0,
            Control::Scroll(_) => EULA_VIEWPORT,
            Control::Field { .. } => 50.0,
            Control::Check { .. } | Control::Radio { .. } => 24.0,
            Control::Choice { .. } => 30.0,
            Control::Button { .. } => BUTTON_H,
        }
    }

    /// Card and control rects for a `width` x `height` client area. Consecutive buttons share
    /// one right-aligned row at the bottom of the card.
    pub fn layout(&self, width: f32, height: f32) -> ModalLayout {
        let controls = self.controls();
        let card_w = self.card_width().min((width - 32.0).max(200.0));
        let inner_w = card_w - 2.0 * PAD;
        // Heights first, so the card can be centered.
        let mut total = PAD;
        let mut i = 0;
        while i < controls.len() {
            if matches!(controls[i], Control::Button { .. }) {
                while i < controls.len() && matches!(controls[i], Control::Button { .. }) {
                    i += 1;
                }
                total += 10.0 + BUTTON_H + GAP;
            } else {
                total += Self::row_height(&controls[i]) + GAP;
                i += 1;
            }
        }
        total += PAD - GAP;
        let x = ((width - card_w) / 2.0).max(0.0);
        let y = ((height - total) / 2.0).max(8.0);
        let card = Rect::new(x, y, card_w, total);

        let mut items = vec![Rect::new(0.0, 0.0, 0.0, 0.0); controls.len()];
        let mut cy = y + PAD;
        let mut i = 0;
        while i < controls.len() {
            if matches!(controls[i], Control::Button { .. }) {
                let start = i;
                while i < controls.len() && matches!(controls[i], Control::Button { .. }) {
                    i += 1;
                }
                cy += 10.0;
                let mut bx = x + card_w - PAD;
                for j in (start..i).rev() {
                    let Control::Button { label, .. } = &controls[j] else {
                        continue;
                    };
                    let w = Self::button_width(label);
                    bx -= w;
                    items[j] = Rect::new(bx, cy, w, BUTTON_H);
                    bx -= 8.0;
                }
                cy += BUTTON_H + GAP;
            } else {
                let h = Self::row_height(&controls[i]);
                items[i] = Rect::new(x + PAD, cy, inner_w, h);
                cy += h + GAP;
                i += 1;
            }
        }
        ModalLayout { card, items }
    }

    // ------------------------------------------------------------------ input

    fn stops(controls: &[Control]) -> Vec<usize> {
        controls
            .iter()
            .enumerate()
            .filter(|(_, c)| c.is_focusable())
            .map(|(i, _)| i)
            .collect()
    }

    /// Index (into `controls`) of the focused control.
    pub fn focused_control(&self) -> Option<usize> {
        let controls = self.controls();
        let stops = Self::stops(&controls);
        stops.get(self.focus.min(stops.len().saturating_sub(1))).copied()
    }

    fn focused_field(&self) -> Option<usize> {
        let controls = self.controls();
        match self.focused_control().and_then(|i| controls.get(i)) {
            Some(Control::Field { field, .. }) => Some(*field),
            _ => None,
        }
    }

    /// Moves focus forward (`Tab`) or backward (`Shift+Tab`), wrapping inside the card.
    pub fn cycle_focus(&mut self, back: bool) {
        let n = Self::stops(&self.controls()).len();
        if n == 0 {
            return;
        }
        let cur = self.focus.min(n - 1);
        self.focus = if back { (cur + n - 1) % n } else { (cur + 1) % n };
    }

    /// `WM_KEYDOWN` while the layer is open. `vk` is the Win32 virtual key.
    pub fn key_down(
        &mut self,
        vk: u16,
        ctrl: bool,
        shift: bool,
        alt: bool,
        clipboard: &mut dyn Clipboard,
    ) -> ModalEffect {
        if !self.is_open() {
            return ModalEffect::Ignored;
        }
        const TAB: u16 = 0x09;
        const RETURN: u16 = 0x0D;
        const ESCAPE: u16 = 0x1B;
        const SPACE: u16 = 0x20;
        match vk {
            TAB => {
                self.cycle_focus(shift);
                return ModalEffect::Handled;
            }
            ESCAPE => return self.modal_key(ModalKey::Escape),
            RETURN => {
                let controls = self.controls();
                return match self.focused_control().map(|i| &controls[i]) {
                    Some(Control::Field { .. }) | None => self.modal_key(ModalKey::Enter),
                    Some(control) => match control.action() {
                        Some(action) => self.activate(action),
                        None => self.modal_key(ModalKey::Enter),
                    },
                };
            }
            _ => {}
        }
        if let Some(field) = self.focused_field() {
            let key = match vk {
                0x25 => Some(TextKey::Left),
                0x27 => Some(TextKey::Right),
                0x24 => Some(TextKey::Home),
                0x23 => Some(TextKey::End),
                0x08 => Some(TextKey::Backspace),
                0x2E => Some(TextKey::Delete),
                0x41..=0x5A if ctrl => Some(TextKey::Char((vk as u8 as char).to_ascii_lowercase())),
                _ => None,
            };
            if let Some(key) = key {
                let outcome = self.fields[field].handle_key(key, mods(ctrl, shift, alt), clipboard);
                if outcome == TextInputOutcome::Edited {
                    return self.sync_field(field);
                }
            }
            return ModalEffect::Handled;
        }
        if vk == SPACE {
            let controls = self.controls();
            if let Some(action) = self.focused_control().and_then(|i| controls[i].action()) {
                return self.activate(action);
            }
        }
        if (0x25..=0x28).contains(&vk) {
            self.cycle_focus(matches!(vk, 0x25 | 0x26));
        }
        ModalEffect::Handled
    }

    /// `WM_CHAR` while the layer is open: printable text goes to the focused field.
    pub fn char_input(&mut self, ch: char) -> ModalEffect {
        if !self.is_open() {
            return ModalEffect::Ignored;
        }
        if ch.is_control() {
            return ModalEffect::Handled;
        }
        match self.focused_field() {
            Some(field) => {
                self.fields[field].insert_char(ch);
                self.sync_field(field)
            }
            None => ModalEffect::Handled,
        }
    }

    /// Mouse wheel over the card (scrolls the EULA).
    pub fn wheel(&mut self, notches: f32) -> ModalEffect {
        if !self.is_open() {
            return ModalEffect::Ignored;
        }
        if let Some(Modal::LicenseGate(gate)) = &mut self.modal {
            gate.handle(LicenseGateIntent::Wheel((notches * 120.0) as i32));
        }
        ModalEffect::Handled
    }

    /// Left click at `p` (client DIPs). Clicks outside the card are swallowed (focus trap).
    pub fn click(&mut self, p: Point, width: f32, height: f32) -> ModalEffect {
        if !self.is_open() {
            return ModalEffect::Ignored;
        }
        let layout = self.layout(width, height);
        let controls = self.controls();
        let Some(index) = layout.items.iter().position(|r| r.contains(p)) else {
            return ModalEffect::Handled;
        };
        if let Some(stop) = Self::stops(&controls).iter().position(|&i| i == index) {
            self.focus = stop;
        }
        match controls[index].action() {
            Some(action) => self.activate(action),
            None => ModalEffect::Handled,
        }
    }

    /// Answer to [`ModalEffect::PickFolder`] (`None` when the picker was cancelled).
    pub fn folder_picked(&mut self, folder: Option<String>) -> ModalEffect {
        match &mut self.modal {
            Some(Modal::DefaultFolder(m)) => {
                let out = m.handle(DefaultFolderIntent::Picked(folder));
                self.default_folder_effect(out)
            }
            Some(Modal::NewSection(m)) => {
                m.handle(NewSectionIntent::FolderPicked(folder));
                if self.fields.first().is_some_and(|f| f.text().trim().is_empty()) {
                    if let Some(Modal::NewSection(m)) = &self.modal {
                        if !m.uses_default_folder() {
                            let name = atlasterm_core::git::path_leaf_name(m.folder());
                            self.fields[0].set_text(&name);
                            self.sync_field(0);
                        }
                    }
                }
                ModalEffect::Handled
            }
            _ => ModalEffect::Handled,
        }
    }

    /// Supplies the bootstrap plan for the New Worktree modal's current repository.
    pub fn set_bootstrap_plan(&mut self, plan: Option<atlasterm_core::git::bootstrap::BootstrapPlan>) {
        if let Some(Modal::NewWorktree { model, .. }) = &mut self.modal {
            model.set_bootstrap_plan(plan);
        }
    }

    fn sync_field(&mut self, field: usize) -> ModalEffect {
        let text = self.fields[field].text().to_string();
        match &mut self.modal {
            Some(Modal::NewSection(m)) => {
                m.handle(NewSectionIntent::SetName(text));
            }
            Some(Modal::NewAgent(m)) => {
                let intent = match field {
                    0 => NewAgentIntent::SetLabel(text),
                    1 => NewAgentIntent::SetCwd(text),
                    _ => NewAgentIntent::SetPrompt(text),
                };
                m.handle(intent);
            }
            Some(Modal::NewWorktree { model, .. }) => {
                let intent = match field {
                    0 => NewWorktreeIntent::SetBranch(text),
                    _ => NewWorktreeIntent::SetBase(text),
                };
                model.handle(intent);
            }
            _ => {}
        }
        ModalEffect::Handled
    }

    fn finish(&mut self, effect: ModalEffect) -> ModalEffect {
        if !matches!(
            effect,
            ModalEffect::Handled | ModalEffect::Ignored | ModalEffect::PickFolder(_)
        ) {
            self.close();
        }
        effect
    }

    fn default_folder_effect(&mut self, out: DefaultFolderOutcome) -> ModalEffect {
        match out {
            DefaultFolderOutcome::None => ModalEffect::Handled,
            DefaultFolderOutcome::RequestPick => ModalEffect::PickFolder(FolderPurpose::DefaultFolder),
            DefaultFolderOutcome::Set(path) => self.finish(ModalEffect::DefaultFolderSet(path)),
        }
    }

    fn pop_prompt(&mut self, result: PromptResult) -> ModalEffect {
        self.prompts.pop();
        self.reset_focus();
        ModalEffect::Prompt(result)
    }

    /// Forwards Enter / Esc to the current modal's view model.
    fn modal_key(&mut self, key: ModalKey) -> ModalEffect {
        match &mut self.modal {
            Some(Modal::LicenseGate(gate)) => {
                // Esc never dismisses the gate.
                gate.handle(LicenseGateIntent::Key(key));
                ModalEffect::Handled
            }
            Some(Modal::DefaultFolder(m)) => {
                let out = m.handle(DefaultFolderIntent::Key(key));
                self.default_folder_effect(out)
            }
            Some(Modal::IntegrationOffer(m)) => {
                let out = m.handle(IntegrationOfferIntent::Key(key));
                self.offer_effect(out)
            }
            Some(Modal::About(m)) => match m.handle(AboutIntent::Key(key)) {
                AboutOutcome::Close => self.finish(ModalEffect::Closed),
                AboutOutcome::None => ModalEffect::Handled,
            },
            Some(Modal::NewSection(m)) => {
                let out = m.handle(NewSectionIntent::Key(key));
                self.new_section_effect(out)
            }
            Some(Modal::RemoveSection(m)) => {
                let out = m.handle(RemoveSectionIntent::Key(key));
                self.remove_section_effect(out)
            }
            Some(Modal::NewAgent(m)) => {
                let out = m.handle(NewAgentIntent::Key(key));
                self.new_agent_effect(out)
            }
            Some(Modal::NewWorktree { model, .. }) => {
                let out = model.handle(NewWorktreeIntent::Key(key));
                self.new_worktree_effect(out)
            }
            Some(Modal::RemoveWorktree(m)) => {
                let out = m.handle(RemoveWorktreeIntent::Key(key));
                self.remove_worktree_effect(out)
            }
            None => self.prompt_intent(PromptInput::Key(key)),
        }
    }

    fn offer_effect(&mut self, out: IntegrationOfferOutcome) -> ModalEffect {
        match out {
            IntegrationOfferOutcome::None => ModalEffect::Handled,
            other => self.finish(ModalEffect::Integrations(other)),
        }
    }

    fn new_section_effect(&mut self, out: NewSectionOutcome) -> ModalEffect {
        match out {
            NewSectionOutcome::None => ModalEffect::Handled,
            NewSectionOutcome::RequestPick => ModalEffect::PickFolder(FolderPurpose::NewSection),
            NewSectionOutcome::Create { name, folder } => {
                self.finish(ModalEffect::CreateSection { name, folder })
            }
            NewSectionOutcome::Cancel => self.finish(ModalEffect::Closed),
        }
    }

    fn remove_section_effect(&mut self, out: RemoveSectionOutcome) -> ModalEffect {
        match out {
            RemoveSectionOutcome::None => ModalEffect::Handled,
            RemoveSectionOutcome::Remove {
                section_id,
                move_sessions_to,
                saved_commands,
            } => self.finish(ModalEffect::RemoveSection {
                section_id,
                move_sessions_to,
                saved_commands,
            }),
            RemoveSectionOutcome::Cancel => self.finish(ModalEffect::Closed),
        }
    }

    fn new_agent_effect(&mut self, out: NewAgentOutcome) -> ModalEffect {
        match out {
            NewAgentOutcome::None => ModalEffect::Handled,
            NewAgentOutcome::Launch(req) => self.finish(ModalEffect::LaunchAgent(req)),
            NewAgentOutcome::Cancel => self.finish(ModalEffect::Closed),
        }
    }

    fn new_worktree_effect(&mut self, out: NewWorktreeOutcome) -> ModalEffect {
        match out {
            NewWorktreeOutcome::None => ModalEffect::Handled,
            NewWorktreeOutcome::Create(req) => self.finish(ModalEffect::CreateWorktree(req)),
            NewWorktreeOutcome::Cancel => self.finish(ModalEffect::Closed),
        }
    }

    fn remove_worktree_effect(&mut self, out: RemoveWorktreeOutcome) -> ModalEffect {
        match out {
            RemoveWorktreeOutcome::None => ModalEffect::Handled,
            RemoveWorktreeOutcome::Remove { path, force } => {
                self.finish(ModalEffect::RemoveWorktree { path, force })
            }
            RemoveWorktreeOutcome::Cancel => self.finish(ModalEffect::Closed),
        }
    }

    fn prompt_intent(&mut self, input: PromptInput) -> ModalEffect {
        let pane = self.prompts.current_pane().map(str::to_string);
        let Some(prompt) = self.prompts.current_mut() else {
            return ModalEffect::Ignored;
        };
        match prompt {
            TerminalPrompt::MultilinePaste(p) => {
                let intent = match input {
                    PromptInput::Key(k) => MultilinePasteIntent::Key(k),
                    PromptInput::Action(ModalAction::Paste) => MultilinePasteIntent::Paste,
                    PromptInput::Action(ModalAction::PasteOneLine) => {
                        MultilinePasteIntent::PasteAsOneLine
                    }
                    PromptInput::Action(ModalAction::ToggleDontAsk) => {
                        MultilinePasteIntent::ToggleDontAskAgain
                    }
                    PromptInput::Action(_) => MultilinePasteIntent::Cancel,
                };
                match p.handle(intent) {
                    MultilinePasteOutcome::None => ModalEffect::Handled,
                    outcome => self.pop_prompt(PromptResult::Paste { pane, outcome }),
                }
            }
            TerminalPrompt::Osc52(p) => {
                let intent = match input {
                    PromptInput::Key(k) => Osc52Intent::Key(k),
                    PromptInput::Action(ModalAction::Allow) => Osc52Intent::Allow,
                    PromptInput::Action(ModalAction::Always) => Osc52Intent::Always,
                    PromptInput::Action(ModalAction::Never) => Osc52Intent::Never,
                    PromptInput::Action(_) => Osc52Intent::Key(ModalKey::Escape),
                };
                match p.handle(intent) {
                    Osc52Outcome::None => ModalEffect::Handled,
                    outcome => self.pop_prompt(PromptResult::Osc52 { pane, outcome }),
                }
            }
            TerminalPrompt::Update(p) => {
                let intent = match input {
                    PromptInput::Key(k) => UpdateIntent::Key(k),
                    PromptInput::Action(ModalAction::Download) => UpdateIntent::Download,
                    PromptInput::Action(ModalAction::Skip) => UpdateIntent::SkipThisVersion,
                    PromptInput::Action(_) => UpdateIntent::Later,
                };
                match p.handle(intent) {
                    UpdateOutcome::None => ModalEffect::Handled,
                    outcome => self.pop_prompt(PromptResult::Update(outcome)),
                }
            }
        }
    }

    /// Runs a control's action against the current view model.
    pub fn activate(&mut self, action: ModalAction) -> ModalEffect {
        use ModalAction as A;
        if self.showing_prompt() {
            return self.prompt_intent(PromptInput::Action(action));
        }
        match &mut self.modal {
            Some(Modal::LicenseGate(gate)) => match action {
                A::Agree => match gate.handle(LicenseGateIntent::Agree) {
                    LicenseGateOutcome::Accept => self.finish(ModalEffect::EulaAccepted),
                    _ => ModalEffect::Handled,
                },
                A::Quit => match gate.handle(LicenseGateIntent::Quit) {
                    LicenseGateOutcome::Quit => ModalEffect::Quit,
                    _ => ModalEffect::Handled,
                },
                _ => ModalEffect::Handled,
            },
            Some(Modal::DefaultFolder(m)) => {
                let out = match action {
                    A::ChooseFolder => m.handle(DefaultFolderIntent::Choose),
                    A::UseHome => m.handle(DefaultFolderIntent::UseHome),
                    _ => DefaultFolderOutcome::None,
                };
                self.default_folder_effect(out)
            }
            Some(Modal::IntegrationOffer(m)) => {
                let out = match action {
                    A::ToggleOffer(i) => m.handle(IntegrationOfferIntent::Toggle(i)),
                    A::Install => m.handle(IntegrationOfferIntent::Install),
                    A::NotNow => m.handle(IntegrationOfferIntent::NotNow),
                    _ => IntegrationOfferOutcome::None,
                };
                self.offer_effect(out)
            }
            Some(Modal::About(m)) => match m.handle(AboutIntent::Close) {
                AboutOutcome::Close => self.finish(ModalEffect::Closed),
                AboutOutcome::None => ModalEffect::Handled,
            },
            Some(Modal::NewSection(m)) => {
                let out = match action {
                    A::UseDefaultFolder => m.handle(NewSectionIntent::UseDefaultFolder),
                    A::ChooseFolder => m.handle(NewSectionIntent::ChooseFolder),
                    A::Create => m.handle(NewSectionIntent::Submit),
                    A::Cancel => m.handle(NewSectionIntent::Cancel),
                    _ => NewSectionOutcome::None,
                };
                self.new_section_effect(out)
            }
            Some(Modal::RemoveSection(m)) => {
                let out = match action {
                    A::MoveSessionsTo(Some(i)) => match m.targets().get(i).map(|t| t.id.clone()) {
                        Some(id) => m.handle(RemoveSectionIntent::MoveSessionsTo(id)),
                        None => RemoveSectionOutcome::None,
                    },
                    A::MoveSessionsTo(None) => m.handle(RemoveSectionIntent::CloseSessions),
                    A::SavedMoveToAll => m.handle(RemoveSectionIntent::MoveSavedCommandsToAll),
                    A::SavedDelete => m.handle(RemoveSectionIntent::DeleteSavedCommands),
                    A::Remove => m.handle(RemoveSectionIntent::Submit),
                    A::Cancel => m.handle(RemoveSectionIntent::Cancel),
                    _ => RemoveSectionOutcome::None,
                };
                self.remove_section_effect(out)
            }
            Some(Modal::NewAgent(m)) => {
                let out = match action {
                    A::NextAgent => {
                        let choices = m.choices();
                        let i = choices.iter().position(|c| c == m.selected()).unwrap_or(0);
                        let next = choices[(i + 1) % choices.len()].clone();
                        m.handle(NewAgentIntent::SelectAgent(next))
                    }
                    A::NextPlacement => {
                        let all = m.placements();
                        let i = all.iter().position(|p| *p == m.placement()).unwrap_or(0);
                        m.handle(NewAgentIntent::SetPlacement(all[(i + 1) % all.len()]))
                    }
                    A::Launch => m.handle(NewAgentIntent::Submit),
                    A::Cancel => m.handle(NewAgentIntent::Cancel),
                    _ => NewAgentOutcome::None,
                };
                self.new_agent_effect(out)
            }
            Some(Modal::NewWorktree { model, agents }) => {
                let out = match action {
                    A::NextRepo => {
                        let n = model.repos().len();
                        let cur = model
                            .repo()
                            .and_then(|r| model.repos().iter().position(|x| x == r))
                            .unwrap_or(0);
                        if n > 0 {
                            model.handle(NewWorktreeIntent::SelectRepo((cur + 1) % n))
                        } else {
                            NewWorktreeOutcome::None
                        }
                    }
                    A::NextLaunchAgent => {
                        // None → first agent → … → last agent → None.
                        let next = match model.launch_agent() {
                            None => agents.first().cloned(),
                            Some(cur) => agents
                                .iter()
                                .position(|a| a == cur)
                                .and_then(|i| agents.get(i + 1))
                                .cloned(),
                        };
                        model.handle(NewWorktreeIntent::SetLaunchAgent(next))
                    }
                    A::ToggleBootstrap => model.handle(NewWorktreeIntent::ToggleBootstrap),
                    A::TogglePreview => model.handle(NewWorktreeIntent::TogglePreview),
                    A::Create => model.handle(NewWorktreeIntent::Submit),
                    A::Cancel => model.handle(NewWorktreeIntent::Cancel),
                    _ => NewWorktreeOutcome::None,
                };
                // The suggested branch follows the launch agent until the user edits it.
                let branch = model.branch().to_string();
                if self.fields.first().is_some_and(|f| f.text() != branch) {
                    self.fields[0].set_text(&branch);
                }
                self.new_worktree_effect(out)
            }
            Some(Modal::RemoveWorktree(m)) => {
                let out = match action {
                    A::ToggleForce => m.handle(RemoveWorktreeIntent::ToggleForce),
                    A::Remove => m.handle(RemoveWorktreeIntent::Submit),
                    A::Cancel => m.handle(RemoveWorktreeIntent::Cancel),
                    _ => RemoveWorktreeOutcome::None,
                };
                self.remove_worktree_effect(out)
            }
            None => ModalEffect::Ignored,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum PromptInput {
    Key(ModalKey),
    Action(ModalAction),
}

// ---------------------------------------------------------------------- painting

#[cfg(windows)]
mod paint {
    use super::*;
    use atlasterm_core::theme::Rgb;
    use atlasterm_core::ui_kit::UiPalette;
    use atlasterm_win::d2d_painter::{D2DPainter, TextAlign, UiFont, UiFontSize};

    fn line(painter: &mut D2DPainter, text: &str, rect: Rect, color: Rgb, font: UiFont) {
        let r = Rect::new(rect.x, rect.y + (rect.height - 16.0) / 2.0, rect.width, 16.0);
        painter.draw_text_clipped(text, font, r, color, TextAlign::Leading);
    }

    impl ModalLayer {
        /// Paints the scrim and the card over a `width` x `height` client area.
        pub fn paint(&mut self, painter: &mut D2DPainter, pal: &UiPalette, width: f32, height: f32) {
            if !self.is_open() {
                return;
            }
            let layout = self.layout(width, height);
            let controls = self.controls();
            let focused = self.focused_control();
            painter.fill_rect_alpha(Rect::new(0.0, 0.0, width, height), Rgb::new(0, 0, 0), 0.5);
            painter.fill_rounded_rect(layout.card, 8.0, pal.panel);
            painter.stroke_rect(layout.card, pal.border);
            let regular = UiFont::Regular(UiFontSize::S12);
            for (i, (control, rect)) in controls.iter().zip(&layout.items).enumerate() {
                let rect = *rect;
                let is_focused = focused == Some(i);
                match control {
                    Control::Title(t) => {
                        line(painter, t, rect, pal.text, UiFont::Semibold(UiFontSize::S15))
                    }
                    Control::Text(t) => line(painter, t, rect, pal.muted, regular),
                    Control::Mono(t) => line(painter, t, rect, pal.text, UiFont::Mono(UiFontSize::S12)),
                    Control::Scroll(lines) => {
                        if let Some(Modal::LicenseGate(gate)) = &mut self.modal {
                            gate.set_viewport(rect.height);
                            gate.set_content_height(lines.len() as f32 * LINE_H + 8.0);
                        }
                        let offset = match &self.modal {
                            Some(Modal::LicenseGate(gate)) => gate.scroll().offset(),
                            _ => 0.0,
                        };
                        painter.fill_rect(rect, pal.canvas);
                        painter.stroke_rect(rect, pal.border);
                        painter.push_clip(rect.inset(1.0, 1.0));
                        let first = (offset / LINE_H) as usize;
                        let visible = (rect.height / LINE_H) as usize + 2;
                        for (n, text) in lines.iter().enumerate().skip(first).take(visible) {
                            let y = rect.y + 4.0 + n as f32 * LINE_H - offset;
                            let r = Rect::new(rect.x + 8.0, y, rect.width - 16.0, LINE_H);
                            painter.draw_text_clipped(text, regular, r, pal.text, TextAlign::Leading);
                        }
                        painter.pop_clip();
                    }
                    Control::Field { label, field } => {
                        line(painter, label, Rect::new(rect.x, rect.y, rect.width, 16.0), pal.muted, regular);
                        let input = Rect::new(rect.x, rect.y + 18.0, rect.width, 28.0);
                        painter.fill_rounded_rect(input, 4.0, pal.canvas);
                        painter.stroke_rect(input, if is_focused { pal.working } else { pal.border });
                        let text = self.fields.get(*field).map(|f| f.text()).unwrap_or("");
                        let inner = input.inset(8.0, 0.0);
                        line(painter, text, inner, pal.text, regular);
                        if is_focused {
                            let caret = self.fields.get(*field).map(|f| f.caret()).unwrap_or(0);
                            let before = text.get(..caret).unwrap_or(text).chars().count();
                            let x = (inner.x + before as f32 * CHAR_W).min(inner.right());
                            painter.draw_line(
                                Point::new(x, input.y + 6.0),
                                Point::new(x, input.bottom() - 6.0),
                                pal.text,
                                1.0,
                            );
                        }
                    }
                    Control::Check { label, checked, .. } | Control::Radio { label, selected: checked, .. } => {
                        let is_radio = matches!(control, Control::Radio { .. });
                        let bx = Rect::new(rect.x, rect.y + 5.0, 14.0, 14.0);
                        painter.fill_rounded_rect(bx, if is_radio { 7.0 } else { 3.0 }, pal.canvas);
                        painter.stroke_rect(bx, if is_focused { pal.working } else { pal.border });
                        if *checked {
                            painter.fill_rounded_rect(bx.inset(3.0, 3.0), if is_radio { 4.0 } else { 1.5 }, pal.working);
                        }
                        let text_rect = Rect::new(rect.x + 22.0, rect.y, rect.width - 22.0, rect.height);
                        line(painter, label, text_rect, pal.text, regular);
                    }
                    Control::Choice { label, value, .. } => {
                        let (l, r) = rect.split_left(140.0);
                        line(painter, label, l, pal.muted, regular);
                        painter.fill_rounded_rect(r, 4.0, pal.elevated);
                        if is_focused {
                            painter.stroke_rect(r, pal.working);
                        }
                        line(painter, &format!("{value}  \u{25B8}"), r.inset(8.0, 0.0), pal.text, regular);
                    }
                    Control::Button { label, primary, enabled, .. } => {
                        let (fill, fg) = match (*primary, *enabled) {
                            (_, false) => (pal.elevated, pal.muted),
                            (true, true) => (pal.working, pal.canvas),
                            (false, true) => (pal.elevated, pal.text),
                        };
                        painter.fill_rounded_rect(rect, 4.0, fill);
                        if is_focused {
                            painter.stroke_rect(rect.inset(-2.0, -2.0), pal.working);
                        }
                        let font = if *primary { UiFont::Semibold(UiFontSize::S12) } else { regular };
                        let r = Rect::new(rect.x, rect.y + (rect.height - 16.0) / 2.0, rect.width, 16.0);
                        painter.draw_text_clipped(label, font, r, fg, TextAlign::Center);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlasterm_core::modals::terminal_prompts::{MultilinePastePrompt, Osc52Prompt};
    use atlasterm_core::ui_kit::MemoryClipboard;

    fn key(layer: &mut ModalLayer, vk: u16, shift: bool) -> ModalEffect {
        layer.key_down(vk, false, shift, false, &mut MemoryClipboard::default())
    }

    #[test]
    fn license_gate_ignores_escape_and_agree_closes() {
        let mut layer = ModalLayer::new();
        layer.open(Modal::LicenseGate(LicenseGate::new(300.0)));
        assert_eq!(key(&mut layer, 0x1B, false), ModalEffect::Handled);
        assert!(layer.is_license_gate());
        assert_eq!(layer.activate(ModalAction::Quit), ModalEffect::Quit);
        assert!(layer.is_license_gate());
        assert_eq!(layer.activate(ModalAction::Agree), ModalEffect::EulaAccepted);
        assert!(!layer.is_open());
    }

    #[test]
    fn first_run_gates_are_not_replaced_by_other_modals() {
        let mut layer = ModalLayer::new();
        layer.open(Modal::LicenseGate(LicenseGate::new(300.0)));
        layer.open(Modal::NewSection(NewSectionModal::new(r"C:\Users\me")));
        layer.open(Modal::About(AboutModal::new()));
        assert!(layer.is_license_gate(), "the gate stays up");
        layer.open(Modal::DefaultFolder(DefaultFolderModal::new(r"C:\Users\me")));
        assert!(matches!(layer.modal(), Some(Modal::DefaultFolder(_))), "next step replaces it");
        layer.open(Modal::About(AboutModal::new()));
        assert!(matches!(layer.modal(), Some(Modal::DefaultFolder(_))));
        layer.close();
        layer.open(Modal::About(AboutModal::new()));
        assert!(matches!(layer.modal(), Some(Modal::About(_))));
    }

    #[test]
    fn new_section_types_name_and_enter_creates() {
        let mut layer = ModalLayer::new();
        layer.open(Modal::NewSection(NewSectionModal::new(r"C:\Users\me")));
        assert_eq!(key(&mut layer, 0x0D, false), ModalEffect::Handled, "empty name blocks Create");
        for ch in "api".chars() {
            layer.char_input(ch);
        }
        assert_eq!(
            key(&mut layer, 0x0D, false),
            ModalEffect::CreateSection {
                name: "api".into(),
                folder: r"C:\Users\me".into()
            }
        );
        assert!(!layer.is_open());
    }

    #[test]
    fn tab_focus_wraps_inside_the_card() {
        let mut layer = ModalLayer::new();
        layer.open(Modal::NewSection(NewSectionModal::new("C:\\")));
        let stops = ModalLayer::stops(&layer.controls()).len();
        assert_eq!(layer.focus(), 0, "name field focused first");
        for _ in 0..stops {
            key(&mut layer, 0x09, false);
        }
        assert_eq!(layer.focus(), 0);
        key(&mut layer, 0x09, true);
        assert_eq!(layer.focus(), stops - 1);
    }

    #[test]
    fn prompts_queue_fifo_and_hold_pane_input() {
        let mut layer = ModalLayer::new();
        layer.push_prompt(
            Some("p1"),
            TerminalPrompt::MultilinePaste(MultilinePastePrompt::new("a\nb")),
        );
        layer.push_prompt(Some("p2"), TerminalPrompt::Osc52(Osc52Prompt::new()));
        assert!(layer.holds_input_for("p1"));
        assert!(!layer.holds_input_for("p2"));
        let effect = layer.activate(ModalAction::Paste);
        assert!(matches!(
            effect,
            ModalEffect::Prompt(PromptResult::Paste { pane: Some(ref p), .. }) if p == "p1"
        ));
        assert!(layer.holds_input_for("p2"));
        assert!(matches!(
            layer.activate(ModalAction::Always),
            ModalEffect::Prompt(PromptResult::Osc52 { outcome: Osc52Outcome::Always, .. })
        ));
        assert!(!layer.is_open());
    }

    #[test]
    fn clicks_hit_buttons_and_outside_clicks_are_trapped() {
        let mut layer = ModalLayer::new();
        layer.open(Modal::About(AboutModal::new()));
        assert_eq!(layer.click(Point::new(1.0, 1.0), 1200.0, 900.0), ModalEffect::Handled);
        assert!(layer.is_open());
        let layout = layer.layout(1200.0, 900.0);
        let close = *layout.items.last().unwrap();
        assert_eq!(layer.click(close.center(), 1200.0, 900.0), ModalEffect::Closed);
        assert!(!layer.is_open());
    }

    #[test]
    fn wrap_text_respects_width() {
        let lines = wrap_text("one two three four five", 9);
        assert!(lines.iter().all(|l| l.chars().count() <= 9));
        assert_eq!(lines.join(" "), "one two three four five");
    }
}
