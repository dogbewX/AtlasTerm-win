//! Agent attention notifications: pure policy, routing, sound gating, tray/title models and
//! Windows toast XML (spec 05). Nothing here touches Win32, the UI or clocks; callers inject
//! the session snapshot, focus, preferences and `now_ms`.

use serde::{Deserialize, Serialize};

use crate::agents::AgentState;
use crate::config::AppConfig;
use crate::session::Session;

pub mod policy;
pub mod routing;
pub mod toast_xml;
pub mod tray_model;

pub use policy::NotificationPolicy;
pub use routing::{effective_sound, route};
pub use toast_xml::toast_xml;
pub use tray_model::{
    build_tray_menu, main_window_title, summarize, tooltip, tray_left_click, AttentionSummary,
    TrayClickAction, TrayCommand, TrayEntry,
};

/// Same-pane notifications closer together than this are dropped.
pub const COALESCE_WINDOW_MS: u64 = 10_000;
pub const DEFAULT_DELAY_MS: u64 = 1_500;
pub const MAX_DELAY_MS: u64 = 10_000;

/// Audio cue attached to a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationSound {
    #[default]
    None,
    Done,
    Request,
}

impl NotificationSound {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Done => "done",
            Self::Request => "request",
        }
    }

    /// Parses the wire value (`none|done|request`, case-insensitive); unknown values are `None`.
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "done" => Self::Done,
            "request" => Self::Request,
            _ => Self::None,
        }
    }
}

/// Which channels a notification uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationStyle {
    #[default]
    Auto,
    ToastOnly,
    SystemOnly,
    Both,
    Off,
}

/// Notification preferences, derived from [`AppConfig`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationPrefs {
    pub notify_blocked: bool,
    pub notify_done: bool,
    pub style: NotificationStyle,
    pub delay_ms: u64,
    pub sound_enabled: bool,
    pub sound_muted_agents: Vec<String>,
}

impl Default for NotificationPrefs {
    fn default() -> Self {
        Self {
            notify_blocked: true,
            notify_done: true,
            style: NotificationStyle::Auto,
            delay_ms: DEFAULT_DELAY_MS,
            sound_enabled: true,
            sound_muted_agents: Vec::new(),
        }
    }
}

impl From<&AppConfig> for NotificationPrefs {
    fn from(cfg: &AppConfig) -> Self {
        Self {
            notify_blocked: cfg.notify_blocked,
            notify_done: cfg.notify_done,
            style: cfg.notification_style,
            delay_ms: cfg.notify_delay_ms.min(MAX_DELAY_MS),
            sound_enabled: cfg.sound_enabled,
            sound_muted_agents: cfg.sound_muted_agents.clone(),
        }
    }
}

/// Focus state of the main window. `window_active` means focused, visible and not minimized.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FocusContext {
    pub window_active: bool,
    pub focused_pane_id: Option<String>,
}

impl FocusContext {
    /// True when the user is looking at `pane_id` right now.
    pub fn is_watching(&self, pane_id: &str) -> bool {
        self.window_active && self.focused_pane_id.as_deref() == Some(pane_id)
    }
}

/// A notification the policy decided to deliver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentNotification {
    pub pane_id: String,
    pub kind_id: String,
    pub state: AgentState,
    pub title: String,
    pub body: String,
    pub sound: NotificationSound,
}

/// Delivery channels chosen by [`route`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Channels {
    pub in_app: bool,
    pub system: bool,
}

/// The selected tab's focused pane (or its first pane) in the focused section, matching
/// `SessionModel::focused_pane`.
pub fn focused_pane_id(session: &Session) -> Option<String> {
    let ws_id = session.focused_workspace_id.as_deref()?;
    let ws = session.workspaces.iter().find(|w| w.id == ws_id)?;
    let tab_id = ws.selected_tab_id.as_deref()?;
    let tab = ws.tabs.iter().find(|t| t.id == tab_id)?;
    tab.focused_pane_id
        .as_deref()
        .and_then(|id| tab.layout.find_pane(id))
        .or_else(|| tab.layout.first_pane())
        .map(|p| p.id.clone())
}

/// Display name for an agent: `display_name`, else `kind_id`, else `"Agent"`.
pub(crate) fn agent_label(display_name: &str, kind_id: &str) -> String {
    [display_name, kind_id]
        .iter()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .unwrap_or("Agent")
        .to_string()
}
