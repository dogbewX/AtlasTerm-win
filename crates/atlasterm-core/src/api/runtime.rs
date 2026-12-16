//! Trait seams the `ApiRouter` depends on. No Tauri, Win32, or Tokio types appear here.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::agents::{AgentExplanation, ProcessInfoRecord, StopResult, StopSignal, StopTargets};
use crate::api::events::ApiEventHub;
use crate::api::report_precedence::Clock;
use crate::api::wire::ApiError;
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
