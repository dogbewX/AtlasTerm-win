//! System Tray menu/tooltip model and the main window title with its blocked indicator.

use crate::agents::AgentState;
use crate::session::{Pane, Session};

use super::agent_label;

/// Maximum agent rows in the tray menu.
pub const MAX_TRAY_AGENTS: usize = 10;

/// Agent counts across every pane with an agent record (`Unknown` ignored).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AttentionSummary {
    pub blocked: usize,
    pub done: usize,
    pub working: usize,
    pub idle: usize,
}

/// One tray menu item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEntry {
    Info(String),
    Separator,
    Agent {
        id: String,
        label: String,
    },
    Action {
        id: String,
        label: String,
        enabled: bool,
    },
}

/// A parsed tray menu selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayCommand {
    Agent(String),
    NextBlocked,
    NewAgent,
    Open,
    Settings,
    Quit,
}

impl TrayCommand {
    pub fn from_menu_id(id: &str) -> Option<Self> {
        if let Some(pane) = id.strip_prefix("agent:") {
            return (!pane.is_empty()).then(|| Self::Agent(pane.to_string()));
        }
        match id {
            "next-blocked" => Some(Self::NextBlocked),
            "new-agent" => Some(Self::NewAgent),
            "open" => Some(Self::Open),
            "settings" => Some(Self::Settings),
            "quit" => Some(Self::Quit),
            _ => None,
        }
    }

    pub fn menu_id(&self) -> String {
        match self {
            Self::Agent(pane) => format!("agent:{pane}"),
            Self::NextBlocked => "next-blocked".into(),
            Self::NewAgent => "new-agent".into(),
            Self::Open => "open".into(),
            Self::Settings => "settings".into(),
            Self::Quit => "quit".into(),
        }
    }
}

/// What a left click on the tray icon does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayClickAction {
    JumpToNextBlocked,
    RestoreWindow,
}

fn all_panes(session: &Session) -> impl Iterator<Item = (&str, &Pane)> {
    session.workspaces.iter().flat_map(|w| {
        w.tabs
            .iter()
            .flat_map(|t| t.layout.panes())
            .map(move |p| (w.name.as_str(), p))
    })
}

pub fn summarize(session: &Session) -> AttentionSummary {
    let mut s = AttentionSummary::default();
    for (_, pane) in all_panes(session) {
        match pane.agent.as_ref().map(|a| a.state) {
            Some(AgentState::Blocked) => s.blocked += 1,
            Some(AgentState::Done) => s.done += 1,
            Some(AgentState::Working) => s.working += 1,
            Some(AgentState::Idle) => s.idle += 1,
            _ => {}
        }
    }
    s
}

pub fn tooltip(summary: &AttentionSummary) -> String {
    let parts: Vec<String> = [
        (summary.blocked, "blocked"),
        (summary.done, "done"),
        (summary.working, "working"),
    ]
    .iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, label)| format!("{n} {label}"))
    .collect();
    if parts.is_empty() {
        "AtlasTerm — idle".to_string()
    } else {
        format!("AtlasTerm — {}", parts.join(" · "))
    }
}

fn state_label(state: AgentState) -> &'static str {
    match state {
        AgentState::Blocked => "Blocked",
        AgentState::Done => "Done",
        AgentState::Working => "Working",
        AgentState::Idle => "Idle",
        AgentState::Unknown => "Unknown",
    }
}

pub fn build_tray_menu(session: &Session) -> Vec<TrayEntry> {
    let summary = summarize(session);
    let mut entries = vec![
        TrayEntry::Info(format!(
            "{} blocked · {} done · {} working",
            summary.blocked, summary.done, summary.working
        )),
        TrayEntry::Separator,
    ];

    let mut agents: Vec<(&str, &Pane, AgentState, u64)> = all_panes(session)
        .filter_map(|(section, pane)| {
            let a = pane.agent.as_ref()?;
            (a.state != AgentState::Unknown).then_some((section, pane, a.state, a.since_epoch_ms))
        })
        .collect();
    agents.sort_by(|a, b| {
        b.2.severity()
            .cmp(&a.2.severity())
            .then(a.3.cmp(&b.3))
            .then_with(|| a.1.id.cmp(&b.1.id))
    });
    for (section, pane, state, _) in agents.into_iter().take(MAX_TRAY_AGENTS) {
        let agent = pane
            .agent
            .as_ref()
            .map(|a| agent_label(&a.display_name, &a.kind_id))
            .unwrap_or_else(|| "Agent".to_string());
        entries.push(TrayEntry::Agent {
            id: TrayCommand::Agent(pane.id.clone()).menu_id(),
            label: format!("{} · {agent} — {section}", state_label(state)),
        });
    }

    let action = |cmd: TrayCommand, label: &str, enabled: bool| TrayEntry::Action {
        id: cmd.menu_id(),
        label: label.to_string(),
        enabled,
    };
    entries.push(action(
        TrayCommand::NextBlocked,
        "Jump to Next Blocked",
        summary.blocked > 0,
    ));
    entries.push(TrayEntry::Separator);
    entries.push(action(TrayCommand::NewAgent, "New Agent…", true));
    entries.push(action(TrayCommand::Open, "Open AtlasTerm", true));
    entries.push(action(TrayCommand::Settings, "Settings…", true));
    entries.push(action(TrayCommand::Quit, "Quit AtlasTerm", true));
    entries
}

/// `window_shown` means visible and not minimized.
pub fn tray_left_click(window_shown: bool, blocked: usize) -> TrayClickAction {
    if window_shown && blocked > 0 {
        TrayClickAction::JumpToNextBlocked
    } else {
        TrayClickAction::RestoreWindow
    }
}

/// Native main window title, prefixed with `[● N]` while agents are blocked.
pub fn main_window_title(session: &Session, blocked: usize) -> String {
    let section = session
        .focused_workspace_id
        .as_deref()
        .and_then(|id| session.workspaces.iter().find(|w| w.id == id));
    let tab_label = section.and_then(|ws| {
        let tab_id = ws.selected_tab_id.as_deref()?;
        ws.tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.display_title())
    });
    let label = tab_label
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            section
                .map(|ws| ws.name.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "AtlasTerm".to_string());
    if blocked > 0 {
        format!("[\u{25CF} {blocked}] AtlasTerm — {label}")
    } else {
        format!("AtlasTerm — {label}")
    }
}
