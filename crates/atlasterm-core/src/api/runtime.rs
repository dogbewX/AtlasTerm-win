//! Trait seams the `ApiRouter` depends on. No Tauri, Win32, or Tokio types appear here.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::agents::{AgentExplanation, ProcessInfoRecord, StopResult, StopSignal, StopTargets};
use crate::api::events::ApiEventHub;
use crate::api::report_precedence::Clock;
use crate::api::wire::ApiError;
use crate::git::WorktreeError;
use crate::registry::SessionRegistry;
use crate::session::{MutationOutcome, Session, SessionModel};

/// Boxed one-shot session mutation.
pub type MutateFn<'a> = Box<dyn FnOnce(&mut SessionModel) -> MutationOutcome + 'a>;

/// Read/write access to the live session model (autosave and UI notification live behind it).
pub trait SessionAccess: Send + Sync {
    fn snapshot(&self) -> Session;
    /// Applies `f` to the model and returns the resulting session.
    fn mutate(&self, f: MutateFn<'_>) -> Session;
}

/// Which part of a pane's screen `pane.read` returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadSource {
    Visible,
    Recent,
    Detection,
}

impl ReadSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Recent => "recent",
            Self::Detection => "detection",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "visible" => Some(Self::Visible),
            "recent" => Some(Self::Recent),
            "detection" => Some(Self::Detection),
            _ => None,
        }
    }
}

/// Live terminal operations keyed by internal pane id.
pub trait PaneRuntime: Send + Sync {
    fn send_text(&self, pane: &str, text: &str) -> Result<(), String>;
    fn read_lines(&self, pane: &str, source: ReadSource, count: usize) -> Result<Vec<String>, String>;
    fn shell_pid(&self, pane: &str) -> Option<u32>;
    fn occupant_pid(&self, pane: &str) -> Option<u32>;
    fn process_info(&self, pane: &str) -> Option<ProcessInfoRecord>;
    fn explain(&self, pane: &str) -> Option<AgentExplanation>;
    fn stop_targets(&self, pane: &str) -> Option<StopTargets>;
    fn signal(&self, pane: &str, signal: StopSignal) -> Result<StopResult, String>;
    fn has_live_pty(&self, pane: &str) -> bool;
    /// Blocks until the pane's output changes or `timeout` elapses; returns true on change.
    fn wait_for_output_change(&self, pane: &str, timeout: Duration) -> bool;
}

/// Delivers `notification.show` to the host.
pub trait Notifier: Send + Sync {
    fn show(&self, title: &str, body: &str, sound: &str, pane: Option<&str>, source: &str);
}

/// Injected sleeper so waits are testable without real time.
pub trait Sleeper: Send + Sync {
    fn sleep(&self, duration: Duration);
}

/// Resumes a history session into the live workspace; returns the response payload.
pub trait SessionResumer: Send + Sync {
    fn resume(&self, session_id: &str, params: &Value) -> Result<Value, ApiError>;
}

/// Everything an `ApiRouter` needs.
pub struct RouterDeps {
    pub session: Arc<dyn SessionAccess>,
    pub panes: Arc<dyn PaneRuntime>,
    pub notifier: Arc<dyn Notifier>,
    pub clock: Arc<dyn Clock>,
    pub sleeper: Arc<dyn Sleeper>,
    pub resumer: Arc<dyn SessionResumer>,
    pub registry: Option<Arc<SessionRegistry>>,
    pub hub: Arc<ApiEventHub>,
}

/// `worktree.create` input, already validated by the router.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeCreateRequest {
    pub repo: String,
    pub branch: String,
    pub base: Option<String>,
    pub location: Option<String>,
    /// `None` bootstraps when a config exists.
    pub bootstrap: Option<bool>,
    pub agent: Option<String>,
}

/// Failure from a [`WorktreeRuntime`] call; the router maps it to an API error code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WorktreeRuntimeError {
    #[error(transparent)]
    Git(#[from] WorktreeError),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    InvalidParams(String),
    #[error("{0}")]
    Conflict(String),
}

/// Managed git worktree operations, implemented by the host (`WorktreeService`).
///
/// Results are JSON objects. Any `section_id` / `pane_id` field holding an internal id is
/// expanded by the router into `section` / `pane` objects carrying public `id` and `uuid`.
pub trait WorktreeRuntime: Send + Sync {
    /// Worktrees of `repo`; each entry may carry the matching `section_id`.
    fn list(&self, repo: &str) -> Result<Value, WorktreeRuntimeError>;
    /// Creates the worktree, bootstraps it and opens a section; returns
    /// `{ path, branch, section_id, pane_id, bootstrap }`.
    fn create(&self, request: WorktreeCreateRequest) -> Result<Value, WorktreeRuntimeError>;
    /// Focuses or opens a section for `path`; returns `{ path, section_id, pane_id }`.
    fn open(&self, path: &str, label: Option<&str>) -> Result<Value, WorktreeRuntimeError>;
    /// Removes the worktree at `path` (branch always kept); returns `{ path, section_id }`.
    fn remove(&self, path: &str, force: bool) -> Result<Value, WorktreeRuntimeError>;
}
