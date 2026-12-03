//! Core session, section/workspace, tab, pane, and layout data types.

use serde::{Deserialize, Serialize};

use crate::agents::AgentState;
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
}

impl Session {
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
