//! Data types for `SessionRegistry`, `CommandLogStore`, and `SavedCommandStore`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use crate::agents::AgentState;

/// `agent_kind` used for plain shell rows in `agent_sessions`.
pub const SHELL_KIND: &str = "shell";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionEndReason {
    Exited,
    PaneClosed,
    Killed,
    AppQuit,
}

impl SessionEndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exited => "exited",
            Self::PaneClosed => "pane_closed",
            Self::Killed => "killed",
            Self::AppQuit => "app_quit",
        }
    }

    pub fn from_db(raw: &str) -> Option<Self> {
        match raw {
            "exited" => Some(Self::Exited),
            "pane_closed" => Some(Self::PaneClosed),
            "killed" => Some(Self::Killed),
            "app_quit" => Some(Self::AppQuit),
            _ => None,
        }
    }
}

/// One row of `agent_sessions`. Plain shells use `agent_kind == "shell"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub id: String,
    pub agent_kind: String,
    pub session_ref: Option<String>,
    pub resume_command: Option<Vec<String>>,
    pub launch_command: Vec<String>,
    pub workspace_name: String,
    pub workspace_root: String,
    pub repo_root: Option<String>,
    pub branch_start: Option<String>,
    pub branch_last: Option<String>,
    pub cwd: String,
    pub pane_public_id: Option<String>,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub started_at: f64,
    pub last_active_at: f64,
    pub ended_at: Option<f64>,
    pub last_state: AgentState,
    pub end_reason: Option<SessionEndReason>,
    pub times_resumed: i64,
    pub resumed_at: Option<f64>,
    pub logging_disabled: bool,
}

impl SessionRecord {
    pub fn is_open(&self) -> bool {
        self.ended_at.is_none()
    }

    pub fn is_shell(&self) -> bool {
        self.agent_kind == SHELL_KIND
    }

    pub fn is_resumable(&self) -> bool {
        self.is_shell() || (self.session_ref.is_some() && self.resume_command.is_some())
    }
}

/// Workspace context supplied when registering a new agent or shell session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionWorkspaceInfo {
    pub name: String,
    pub root: String,
    pub repo_root: Option<String>,
    pub branch: Option<String>,
}

/// Filters for [`super::SessionRegistry::list`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionQuery {
    #[serde(default)]
    pub kinds: Option<BTreeSet<String>>,
    #[serde(default)]
    pub workspace_root: Option<String>,
    #[serde(default)]
    pub since: Option<f64>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub only_open: bool,
    #[serde(default)]
    pub only_resumable: bool,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
}

impl SessionQuery {
    pub fn effective_limit(&self) -> i64 {
        self.limit.unwrap_or(200) as i64
    }

    pub fn effective_offset(&self) -> i64 {
        self.offset.unwrap_or(0) as i64
    }
}

/// Escapes `\`, `%`, and `_` for SQLite `LIKE ... ESCAPE '\'`.
pub fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// A trimmed command grouped across all sessions, with its run count and newest run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RankedCommand {
    pub command: String,
    pub count: usize,
    pub last_run: ShellCommandRecord,
}

/// One row of `shell_commands`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellCommandRecord {
    pub id: i64,
    pub session_id: String,
    pub seq: i64,
    pub started_at: f64,
    pub ended_at: Option<f64>,
    pub cwd: String,
    pub command: String,
    pub exit_code: Option<i32>,
    pub output: Option<String>,
    pub output_bytes: i64,
    pub truncated: bool,
}

impl ShellCommandRecord {
    pub fn is_running(&self) -> bool {
        self.ended_at.is_none()
    }

    pub fn duration_secs(&self) -> Option<f64> {
        self.ended_at.map(|end| (end - self.started_at).max(0.0))
    }

    pub fn skipped_bytes(&self) -> i64 {
        if !self.truncated {
            return 0;
        }
        let stored = self.output.as_deref().map_or(0, str::len) as i64;
        (self.output_bytes - stored).max(0)
    }
}

/// A `shell_commands` row joined with session metadata for the global Commands search view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellCommandWithSession {
    #[serde(flatten)]
    pub record: ShellCommandRecord,
    pub session_title: Option<String>,
    pub agent_kind: Option<String>,
    pub workspace_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandLogLimits {
    pub max_commands: usize,
    pub max_output_bytes: usize,
}

impl Default for CommandLogLimits {
    fn default() -> Self {
        Self {
            max_commands: 20_000,
            max_output_bytes: 200 * 1024 * 1024,
        }
    }
}

/// Scope of a saved command entry (spec 29 §A).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SavedCommandScope {
    Session,
    Section,
    All,
}

impl SavedCommandScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Section => "section",
            Self::All => "all",
        }
    }

    pub fn from_db(raw: &str) -> Option<Self> {
        match raw {
            "session" => Some(Self::Session),
            "section" => Some(Self::Section),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

/// One row of `saved_commands`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedCommand {
    pub id: String,
    pub scope: SavedCommandScope,
    pub owner: Option<String>,
    pub name: String,
    pub text: String,
    pub sort: i64,
    pub created_at: f64,
    pub updated_at: f64,
    pub source_command_id: Option<i64>,
}

/// Target resolution for resuming a past session into the live workspace (spec 17).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ResumeTarget {
    FocusPane { pane_id: String },
    NewTab { workspace_id: String },
    NewWorkspace { root: String },
    MissingRoot { root: String },
}
