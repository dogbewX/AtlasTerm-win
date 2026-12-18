//! New Agent… modal (`Ctrl+Alt+N`).

use std::collections::HashMap;

use crate::agents::manifest::AgentManifest;
use crate::agents::resume::{format_command, ShellQuotingStyle};
use crate::ui_kit::{TextInputState, TextKey};

pub const PLAIN_SHELL_LABEL: &str = "Plain Shell";

/// One row of the agent picker. `id` is `None` for Plain Shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentOption {
    pub id: Option<String>,
    pub display_name: String,
}

/// Where the new pane goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    NewTab,
    SplitRight,
    /// An empty grid slot (1-based, as shown).
    Slot(usize),
}

impl Placement {
    pub fn label(self) -> String {
        match self {
            Self::NewTab => "New tab".to_string(),
            Self::SplitRight => "Split right".to_string(),
            Self::Slot(n) => format!("Slot {n}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewAgentButton {
    Launch,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAgentRequest {
    /// Manifest id; `None` for Plain Shell.
    pub agent_id: Option<String>,
    pub label: Option<String>,
    pub placement: Placement,
    pub cwd: String,
    pub initial_prompt: Option<String>,
    /// The command typed into the new pane's shell; `None` for Plain Shell.
    pub command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewAgentOutcome {
    Launch(NewAgentRequest),
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewAgentModal {
    manifests: Vec<AgentManifest>,
    overrides: HashMap<String, Vec<String>>,
    style: ShellQuotingStyle,
    selected: usize,
    label: TextInputState,
    placements: Vec<Placement>,
    placement: Placement,
    cwd: TextInputState,
    prompt: TextInputState,
}

impl NewAgentModal {
    /// `manifests` are the loaded manifests (17 bundled plus user ones), `overrides` is
    /// `config.agent_launch_overrides`, `style` matches the default shell, and `slot` is the
    /// empty grid slot the modal was invoked from.
    pub fn new(
        manifests: Vec<AgentManifest>,
        overrides: HashMap<String, Vec<String>>,
        cwd: &str,
        style: ShellQuotingStyle,
        slot: Option<usize>,
    ) -> Self {
        let mut placements = vec![Placement::NewTab, Placement::SplitRight];
        if let Some(n) = slot {
            placements.push(Placement::Slot(n));
        }
        Self {
            manifests,
            overrides,
            style,
            selected: 0,
            label: TextInputState::single_line(""),
            placement: slot.map(Placement::Slot).unwrap_or(Placement::NewTab),
            placements,
            cwd: TextInputState::single_line(cwd),
            prompt: TextInputState::multi_line(""),
        }
    }

    pub fn title(&self) -> &'static str {
        "New Agent"
    }

    /// Every manifest in order, then Plain Shell.
    pub fn options(&self) -> Vec<AgentOption> {
        self.manifests
            .iter()
            .map(|m| AgentOption {
                id: Some(m.id.clone()),
                display_name: m.display_name.clone(),
            })
            .chain(std::iter::once(AgentOption {
                id: None,
                display_name: PLAIN_SHELL_LABEL.to_string(),
            }))
            .collect()
    }

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn select(&mut self, index: usize) -> bool {
        if index <= self.manifests.len() {
            self.selected = index;
            true
        } else {
            false
        }
    }

    /// Selects a manifest by id; `None` selects Plain Shell.
    pub fn select_id(&mut self, id: Option<&str>) -> bool {
        let index = match id {
            Some(id) => match self.manifests.iter().position(|m| m.id == id) {
                Some(i) => i,
                None => return false,
            },
            None => self.manifests.len(),
        };
        self.selected = index;
        true
    }

    pub fn selected_manifest(&self) -> Option<&AgentManifest> {
        self.manifests.get(self.selected)
    }

    pub fn is_plain_shell(&self) -> bool {
        self.selected_manifest().is_none()
    }

    pub fn placements(&self) -> &[Placement] {
        &self.placements
    }

    pub fn placement(&self) -> Placement {
        self.placement
    }

    pub fn set_placement(&mut self, placement: Placement) -> bool {
        if self.placements.contains(&placement) {
            self.placement = placement;
            true
        } else {
            false
        }
    }

    pub fn label_input_mut(&mut self) -> &mut TextInputState {
        &mut self.label
    }

    pub fn set_label(&mut self, label: &str) {
        self.label.set_text(label);
    }

    pub fn cwd(&self) -> &str {
        self.cwd.text()
    }

    pub fn cwd_input_mut(&mut self) -> &mut TextInputState {
        &mut self.cwd
    }

    pub fn set_cwd(&mut self, cwd: &str) {
        self.cwd.set_text(cwd);
    }

    pub fn prompt_input_mut(&mut self) -> &mut TextInputState {
        &mut self.prompt
    }

    pub fn set_prompt(&mut self, prompt: &str) {
        self.prompt.set_text(prompt);
    }

    fn initial_prompt(&self) -> Option<String> {
        let p = self.prompt.text().trim();
        (!p.is_empty()).then(|| p.to_string())
    }

    /// The launch argv: the `agent_launch_overrides` entry when present, else the manifest's
    /// `launchCommand`, with the initial prompt appended as one argument. `None` for Plain Shell.
    pub fn launch_argv(&self) -> Option<Vec<String>> {
        let manifest = self.selected_manifest()?;
        let mut argv = self
            .overrides
            .get(&manifest.id)
            .filter(|a| !a.is_empty())
            .cloned()
            .unwrap_or_else(|| manifest.launch_command.clone());
        if let Some(prompt) = self.initial_prompt() {
            argv.push(prompt);
        }
        Some(argv)
    }

    /// Live preview, quoted for the target shell; empty for Plain Shell.
    pub fn launch_preview(&self) -> String {
        self.launch_argv()
            .map(|argv| format_command(&argv, self.style))
            .unwrap_or_default()
    }

    pub fn can_launch(&self) -> bool {
        !self.cwd.text().trim().is_empty()
    }

    pub fn submit(&self) -> Option<NewAgentOutcome> {
        if !self.can_launch() {
            return None;
        }
        let label = self.label.text().trim();
        Some(NewAgentOutcome::Launch(NewAgentRequest {
            agent_id: self.selected_manifest().map(|m| m.id.clone()),
            label: (!label.is_empty()).then(|| label.to_string()),
            placement: self.placement,
            cwd: self.cwd.text().trim().to_string(),
            initial_prompt: self.initial_prompt(),
            command: self
                .launch_argv()
                .map(|argv| format_command(&argv, self.style)),
        }))
    }

    pub fn click(&mut self, button: NewAgentButton) -> Option<NewAgentOutcome> {
        match button {
            NewAgentButton::Launch => self.submit(),
            NewAgentButton::Cancel => Some(NewAgentOutcome::Cancel),
        }
    }

    /// Modal-level keys (the layer routes text keys to the focused field first):
    /// Enter launches, Esc cancels.
    pub fn key(&mut self, key: TextKey) -> Option<NewAgentOutcome> {
        match key {
            TextKey::Enter => self.submit(),
            TextKey::Escape => Some(NewAgentOutcome::Cancel),
            _ => None,
        }
    }
}
