//! Core session, section/workspace, tab, pane, and layout data types.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::agents::AgentState;
use crate::api::PublicId;
use crate::session::split_node::{GridOrientation, SplitNode};

pub const CURRENT_SESSION_VERSION: u32 = 2;

/// Root persisted application session state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    #[serde(rename = "v", default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
    #[serde(default)]
    pub focused_workspace_id: Option<String>,
    #[serde(default = "default_true")]
    pub sidebar_visible: bool,
    #[serde(default = "default_true")]
    pub inspector_visible: bool,
    #[serde(default)]
    pub default_folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_workspace_number: Option<u32>,
}

impl Session {
    /// Assigns monotonic public numbers to every workspace, tab and pane lacking one.
    /// Counters never decrease, so numbers are not reused after close.
    pub fn assign_missing_public_ids(&mut self) {
        let mut next_ws = self.next_workspace_number.unwrap_or(1);
        if let Some(max) = self.workspaces.iter().filter_map(|w| w.number).max() {
            next_ws = next_ws.max(max + 1);
        }
        for ws in &mut self.workspaces {
            if ws.number.is_none() {
                ws.number = Some(next_ws);
                next_ws += 1;
            }
            let mut next_tab = ws.next_tab_number.unwrap_or(1);
            if let Some(max) = ws.tabs.iter().filter_map(|t| t.number).max() {
                next_tab = next_tab.max(max + 1);
            }
            let mut next_pane = ws.next_pane_number.unwrap_or(1);
            let max_pane = ws
                .tabs
                .iter()
                .flat_map(|t| t.layout.panes())
                .filter_map(|p| p.number)
                .max();
            if let Some(max) = max_pane {
                next_pane = next_pane.max(max + 1);
            }
            for tab in &mut ws.tabs {
                if tab.number.is_none() {
                    tab.number = Some(next_tab);
                    next_tab += 1;
                }
                tab.layout.for_each_pane_mut(&mut |p| {
                    if p.number.is_none() {
                        p.number = Some(next_pane);
                        next_pane += 1;
                    }
                });
            }
            ws.next_tab_number = Some(next_tab);
            ws.next_pane_number = Some(next_pane);
        }
        self.next_workspace_number = Some(next_ws);
    }

    pub fn public_id_of_workspace(&self, id: &str) -> Option<String> {
        let w = self.workspaces.iter().find(|w| w.id == id)?;
        Some(PublicId::Workspace(w.number?).to_string())
    }

    pub fn public_id_of_tab(&self, id: &str) -> Option<String> {
        self.workspaces.iter().find_map(|w| {
            let t = w.tabs.iter().find(|t| t.id == id)?;
            Some(PublicId::Tab { w: w.number?, t: t.number? }.to_string())
        })
    }

    pub fn public_id_of_pane(&self, id: &str) -> Option<String> {
        self.workspaces.iter().find_map(|w| {
            let p = w.tabs.iter().find_map(|t| t.layout.find_pane(id))?;
            Some(PublicId::Pane { w: w.number?, p: p.number? }.to_string())
        })
    }

    /// Resolves a public id (`w1`) or internal UUID to a workspace.
    pub fn workspace_by_public_id(&self, s: &str) -> Option<&Workspace> {
        if let Some(w) = self.workspaces.iter().find(|w| w.id == s) {
            return Some(w);
        }
        match PublicId::parse(s).ok()? {
            PublicId::Workspace(n) => self.workspaces.iter().find(|w| w.number == Some(n)),
            _ => None,
        }
    }

    /// Resolves a public id (`w1:t2`) or internal UUID to a tab.
    pub fn tab_by_public_id(&self, s: &str) -> Option<&Tab> {
        if let Some(t) = self.workspaces.iter().flat_map(|w| &w.tabs).find(|t| t.id == s) {
            return Some(t);
        }
        match PublicId::parse(s).ok()? {
            PublicId::Tab { w, t } => self
                .workspaces
                .iter()
                .find(|x| x.number == Some(w))?
                .tabs
                .iter()
                .find(|x| x.number == Some(t)),
            _ => None,
        }
    }

    /// Resolves a public id (`w1:p3`) or internal UUID to a pane.
    pub fn pane_by_public_id(&self, s: &str) -> Option<&Pane> {
        if let Some(p) = self.find_pane(s) {
            return Some(p);
        }
        match PublicId::parse(s).ok()? {
            PublicId::Pane { w, p } => self
                .workspaces
                .iter()
                .find(|x| x.number == Some(w))?
                .tabs
                .iter()
                .flat_map(|t| t.layout.panes())
                .find(|x| x.number == Some(p)),
            _ => None,
        }
    }

    pub fn find_pane(&self, pane_id: &str) -> Option<&Pane> {
        self.workspaces
            .iter()
            .flat_map(|w| w.tabs.iter())
            .find_map(|t| t.layout.find_pane(pane_id))
    }

    pub fn workspace_for_pane(&self, pane_id: &str) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| {
            w.tabs
                .iter()
                .any(|t| t.layout.find_pane(pane_id).is_some())
        })
    }
}

/// Alias matching Spec 26 terminology ("Sections") while keeping JSON keys compatible.
pub type Section = Workspace;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub root: String,
    #[serde(default)]
    pub repo_root: Option<String>,
    #[serde(default)]
    pub is_worktree: bool,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub selected_tab_id: Option<String>,
    #[serde(default)]
    pub collapsed_in_sidebar: bool,
    #[serde(default = "default_true")]
    pub pinned: bool,
    #[serde(default)]
    pub logging_disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_tab_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_pane_number: Option<u32>,
    /// Bootstrap metadata recorded when AtlasTerm created this section as a managed
    /// git worktree. Its `env` is applied to every pane spawned in the section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_bootstrap: Option<WorktreeBootstrapState>,
}

/// Persisted result of a worktree bootstrap (`.atlasterm.yaml` / `.aifactory/project.yaml`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeBootstrapState {
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub setup: Option<String>,
    #[serde(default)]
    pub copied: u32,
    #[serde(default)]
    pub linked: Vec<String>,
    #[serde(default)]
    pub skipped: u32,
    #[serde(default)]
    pub config_source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    pub layout: SplitNode,
    #[serde(default)]
    pub focused_pane_id: Option<String>,
    #[serde(default)]
    pub zoomed_pane_id: Option<String>,
    #[serde(default)]
    pub is_grid: bool,
    #[serde(default)]
    pub grid_shape: Option<u8>,
    #[serde(default)]
    pub grid_orientation: GridOrientation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
}

impl Tab {
    /// Returns the display fallback title for this tab when no custom title is set.
    pub fn display_title(&self) -> String {
        if let Some(custom) = self.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return custom.to_string();
        }
        if let Some(shape) = self.grid_shape {
            if self.layout.empty_slots().is_empty() {
                return format!("Grid · {shape}");
            }
            return format!("Layout {shape}");
        }
        if self.is_grid {
            let count = self.layout.panes().len();
            return format!("Grid · {count}");
        }
        if let Some(pane) = self
            .focused_pane_id
            .as_deref()
            .and_then(|id| self.layout.find_pane(id))
            .or_else(|| self.layout.first_pane())
        {
            return pane.display_title();
        }
        "Terminal".to_string()
    }
}

/// Optional shell launch specification bound to a newly created pane.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneShellSpec {
    #[serde(default)]
    pub shell: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub custom_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pane {
    pub id: String,
    pub cwd: String,
    pub title: String,
    #[serde(default)]
    pub custom_title: Option<String>,
    #[serde(default)]
    pub shell: Option<String>,
    #[serde(default)]
    pub shell_args: Vec<String>,
    #[serde(default)]
    pub shell_label: Option<String>,
    #[serde(default)]
    pub agent: Option<Box<AgentRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
}

impl Pane {
    pub fn new(id: String, cwd: String, spec: PaneShellSpec) -> Self {
        let title = spec
            .label
            .clone()
            .unwrap_or_else(|| "Terminal".to_string());
        Self {
            id,
            cwd,
            title,
            custom_title: spec.custom_title.filter(|s| !s.trim().is_empty()),
            shell: spec.shell.filter(|s| !s.trim().is_empty()),
            shell_args: spec.args,
            shell_label: spec.label.filter(|s| !s.trim().is_empty()),
            agent: None,
            number: None,
        }
    }

    pub fn display_title(&self) -> String {
        if let Some(custom) = self
            .custom_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return custom.to_string();
        }
        let trimmed = self.title.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
        if let Some(label) = self
            .shell_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return label.to_string();
        }
        crate::git::path_leaf_name(&self.cwd)
    }
}

/// Live agent metadata attached to a pane (Phase 3, Spec 04/05).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRecord {
    #[serde(alias = "kind")]
    pub kind_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub state: AgentState,
    #[serde(default)]
    pub since_epoch_ms: u64,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub command_line: String,
    #[serde(default)]
    pub command: Vec<String>,
}

fn default_version() -> u32 {
    1
}

fn default_true() -> bool {
    true
}
