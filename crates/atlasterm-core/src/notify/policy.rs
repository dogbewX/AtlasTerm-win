//! Decides when an agent state change deserves a notification.
//!
//! Each `observe` diffs the session against the last seen agent state per pane. A transition
//! into `Blocked` or `Done` starts a pending notification that fires after the configured delay
//! unless the pane flips back, the user focuses it, or it disappears. Fired notifications are
//! coalesced per pane within [`COALESCE_WINDOW_MS`].

use std::collections::{HashMap, HashSet};

use crate::agents::AgentState;
use crate::session::{Pane, Session};

use super::{
    agent_label, AgentNotification, FocusContext, NotificationPrefs, NotificationSound,
    NotificationStyle, COALESCE_WINDOW_MS, MAX_DELAY_MS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pending {
    state: AgentState,
    due_ms: u64,
}

/// Stateful transition tracker; one per app.
#[derive(Debug, Default)]
pub struct NotificationPolicy {
    last_state: HashMap<String, Option<AgentState>>,
    pending: HashMap<String, Pending>,
    last_fired_ms: HashMap<String, u64>,
}

impl NotificationPolicy {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds one session snapshot and returns the notifications due now.
    pub fn observe(
        &mut self,
        session: &Session,
        focus: &FocusContext,
        prefs: &NotificationPrefs,
        now_ms: u64,
    ) -> Vec<AgentNotification> {
        let panes: Vec<&Pane> = session
            .workspaces
            .iter()
            .flat_map(|w| w.tabs.iter())
            .flat_map(|t| t.layout.panes())
            .collect();

        // Detect transitions.
        for pane in &panes {
            let current = pane.agent.as_ref().map(|a| a.state);
            let Some(previous) = self.last_state.insert(pane.id.clone(), current) else {
                continue; // first sighting seeds only
            };
            if previous == current {
                continue;
            }
            let wanted = match current {
                Some(AgentState::Blocked) => prefs.notify_blocked,
                Some(AgentState::Done) => prefs.notify_done,
                _ => false,
            };
            if wanted && prefs.style != NotificationStyle::Off {
                let state = current.unwrap_or_default();
                self.pending.insert(
                    pane.id.clone(),
                    Pending {
                        state,
                        due_ms: now_ms.saturating_add(prefs.delay_ms.min(MAX_DELAY_MS)),
                    },
                );
            }
        }

        // Resolve pending notifications in session order.
        let mut out = Vec::new();
        for pane in &panes {
            let Some(pending) = self.pending.get(&pane.id).copied() else {
                continue;
            };
            let current = pane.agent.as_ref().map(|a| a.state);
            if current != Some(pending.state) || focus.is_watching(&pane.id) {
                self.pending.remove(&pane.id);
                continue;
            }
            if now_ms < pending.due_ms {
                continue;
            }
            self.pending.remove(&pane.id);
            if !still_enabled(pending.state, prefs) {
                continue;
            }
            if let Some(&last) = self.last_fired_ms.get(&pane.id) {
                if now_ms.saturating_sub(last) < COALESCE_WINDOW_MS {
                    continue;
                }
            }
            self.last_fired_ms.insert(pane.id.clone(), now_ms);
            out.push(build_notification(session, pane, pending.state));
        }

        // Forget panes that left the session.
        let live: HashSet<&str> = panes.iter().map(|p| p.id.as_str()).collect();
        self.last_state.retain(|id, _| live.contains(id.as_str()));
        self.pending.retain(|id, _| live.contains(id.as_str()));
        self.last_fired_ms
            .retain(|id, _| live.contains(id.as_str()));

        out
    }
}

fn still_enabled(state: AgentState, prefs: &NotificationPrefs) -> bool {
    prefs.style != NotificationStyle::Off
        && match state {
            AgentState::Blocked => prefs.notify_blocked,
            AgentState::Done => prefs.notify_done,
            _ => false,
        }
}

fn build_notification(session: &Session, pane: &Pane, state: AgentState) -> AgentNotification {
    let (kind_id, display_name, reason) = pane
        .agent
        .as_ref()
        .map(|a| (a.kind_id.as_str(), a.display_name.as_str(), a.reason.trim()))
        .unwrap_or(("", "", ""));
    let agent = agent_label(display_name, kind_id);
    let (title, sound) = if state == AgentState::Blocked {
        (format!("{agent} needs you"), NotificationSound::Request)
    } else {
        (format!("{agent} finished"), NotificationSound::Done)
    };
    let section = session
        .workspace_for_pane(&pane.id)
        .map(|w| w.name.trim())
        .unwrap_or("");
    let body = match (section.is_empty(), reason.is_empty()) {
        (_, true) => section.to_string(),
        (true, false) => reason.to_string(),
        (false, false) => format!("{section} · {reason}"),
    };
    AgentNotification {
        pane_id: pane.id.clone(),
        kind_id: kind_id.to_string(),
        state,
        title,
        body,
        sound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionModel;

    fn session_with(state: Option<AgentState>) -> Session {
        let model = SessionModel::with_noop_probe("C:\\work");
        let mut s = model.snapshot();
        let pane_id = s.workspaces[0].tabs[0].layout.panes()[0].id.clone();
        s.workspaces[0].name = "api".into();
        let pane = s.workspaces[0].tabs[0]
            .layout
            .find_pane_mut(&pane_id)
            .unwrap();
        pane.agent = state.map(|state| {
            Box::new(crate::session::AgentRecord {
                kind_id: "claude".into(),
                display_name: "Claude Code".into(),
                state,
                since_epoch_ms: 0,
                reason: "Approve edit".into(),
                pid: None,
                command_line: String::new(),
                command: Vec::new(),
            })
        });
        s
    }

    #[test]
    fn delay_then_fire_then_coalesce() {
        let mut p = NotificationPolicy::new();
        let prefs = NotificationPrefs::default();
        let focus = FocusContext::default();
        let working = session_with(Some(AgentState::Working));
        assert!(p.observe(&working, &focus, &prefs, 0).is_empty());
        let mut blocked = working.clone();
        let pid = blocked.workspaces[0].tabs[0].layout.panes()[0].id.clone();
        blocked.workspaces[0].tabs[0]
            .layout
            .find_pane_mut(&pid)
            .unwrap()
            .agent
            .as_mut()
            .unwrap()
            .state = AgentState::Blocked;
        assert!(p.observe(&blocked, &focus, &prefs, 100).is_empty());
        let fired = p.observe(&blocked, &focus, &prefs, 1_600);
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].title, "Claude Code needs you");
        assert_eq!(fired[0].body, "api · Approve edit");
        assert_eq!(fired[0].sound, NotificationSound::Request);
        // Flip to working and back within 10 s: coalesced.
        p.observe(&working, &focus, &prefs, 2_000);
        p.observe(&blocked, &focus, &prefs, 2_100);
        assert!(p.observe(&blocked, &focus, &prefs, 4_000).is_empty());
        // After the window it fires again.
        p.observe(&working, &focus, &prefs, 20_000);
        p.observe(&blocked, &focus, &prefs, 20_100);
        assert_eq!(p.observe(&blocked, &focus, &prefs, 21_600).len(), 1);
    }
}
