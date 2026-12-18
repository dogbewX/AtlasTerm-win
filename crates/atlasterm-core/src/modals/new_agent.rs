//! New Agent… modal: agent picker (17 manifests + Plain Shell), label, placement, cwd, prompt,
//! and a live launch-command preview.

use std::collections::HashMap;

use super::ModalKey;
use crate::agents::manifest::AgentManifest;
use crate::agents::resume::{build_launch_command, format_command, ShellQuotingStyle};

pub const PLAIN_SHELL_LABEL: &str = "Plain Shell";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentChoice {
    /// Manifest id.
    Agent(String),
    PlainShell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    NewTab,
    SplitRight,
    /// Empty grid slot the modal was invoked from.
    Slot(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewAgentIntent {
    SelectAgent(AgentChoice),
    SetLabel(String),
    SetPlacement(Placement),
    SetCwd(String),
    SetPrompt(String),
    Submit,
    Cancel,
    Key(ModalKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAgentRequest {
    pub agent: AgentChoice,
    pub label: Option<String>,
    pub placement: Placement,
    pub cwd: String,
    pub initial_prompt: Option<String>,
    /// Launch command line (empty for Plain Shell).
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewAgentOutcome {
    None,
    Launch(NewAgentRequest),
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAgentModal {
    manifests: Vec<AgentManifest>,
    choices: Vec<AgentChoice>,
    overrides: HashMap<String, Vec<String>>,
    style: ShellQuotingStyle,
    selected: AgentChoice,
    label: String,
    placement: Placement,
    slot: Option<usize>,
    cwd: String,
    prompt: String,
}

fn non_blank(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

impl NewAgentModal {
    /// `overrides` is `config.agent_launch_overrides`; `style` quotes for the target shell.
    pub fn new(
        manifests: Vec<AgentManifest>,
        cwd: impl Into<String>,
        overrides: HashMap<String, Vec<String>>,
        style: ShellQuotingStyle,
    ) -> Self {
        let mut choices: Vec<AgentChoice> = manifests
            .iter()
            .map(|m| AgentChoice::Agent(m.id.clone()))
            .collect();
        choices.push(AgentChoice::PlainShell);
        let selected = choices[0].clone();
        Self {
            manifests,
            choices,
            overrides,
            style,
            selected,
            label: String::new(),
            placement: Placement::NewTab,
            slot: None,
            cwd: cwd.into(),
            prompt: String::new(),
        }
    }

    /// Invoked from empty grid slot `n`: `Slot(n)` is offered and preselected.
    pub fn with_slot(mut self, n: usize) -> Self {
        self.slot = Some(n);
        self.placement = Placement::Slot(n);
        self
    }

    pub fn choices(&self) -> &[AgentChoice] {
        &self.choices
    }

    pub fn selected(&self) -> &AgentChoice {
        &self.selected
    }

    /// Display name for a choice.
    pub fn choice_label(&self, choice: &AgentChoice) -> String {
        match choice {
            AgentChoice::PlainShell => PLAIN_SHELL_LABEL.to_string(),
            AgentChoice::Agent(id) => self
                .manifests
                .iter()
                .find(|m| &m.id == id)
                .map(|m| m.display_name.clone())
                .unwrap_or_else(|| id.clone()),
        }
    }

    pub fn placement(&self) -> Placement {
        self.placement
    }

    pub fn placements(&self) -> Vec<Placement> {
        let mut out = vec![Placement::NewTab, Placement::SplitRight];
        if let Some(n) = self.slot {
            out.push(Placement::Slot(n));
        }
        out
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// Live launch command: the agent's override when set, else the manifest launch command.
    pub fn preview(&self) -> String {
        let AgentChoice::Agent(id) = &self.selected else {
            return String::new();
        };
        if let Some(argv) = self.overrides.get(id).filter(|a| !a.is_empty()) {
            return format_command(argv, self.style);
        }
        self.manifests
            .iter()
            .find(|m| &m.id == id)
            .map(|m| build_launch_command(m, self.style))
            .unwrap_or_default()
    }

    pub fn handle(&mut self, intent: NewAgentIntent) -> NewAgentOutcome {
        match intent {
            NewAgentIntent::SelectAgent(choice) => {
                if self.choices.contains(&choice) {
                    self.selected = choice;
                }
                NewAgentOutcome::None
            }
            NewAgentIntent::SetLabel(label) => {
                self.label = label;
                NewAgentOutcome::None
            }
            NewAgentIntent::SetPlacement(placement) => {
                if self.placements().contains(&placement) {
                    self.placement = placement;
                }
                NewAgentOutcome::None
            }
            NewAgentIntent::SetCwd(cwd) => {
                self.cwd = cwd;
                NewAgentOutcome::None
            }
            NewAgentIntent::SetPrompt(prompt) => {
                self.prompt = prompt;
                NewAgentOutcome::None
            }
            NewAgentIntent::Submit | NewAgentIntent::Key(ModalKey::Enter) => {
                NewAgentOutcome::Launch(NewAgentRequest {
                    agent: self.selected.clone(),
                    label: non_blank(&self.label),
                    placement: self.placement,
                    cwd: self.cwd.clone(),
                    initial_prompt: non_blank(&self.prompt),
                    command: self.preview(),
                })
            }
            NewAgentIntent::Cancel | NewAgentIntent::Key(ModalKey::Escape) => {
                NewAgentOutcome::Cancel
            }
            NewAgentIntent::Key(_) => NewAgentOutcome::None,
        }
    }
}
