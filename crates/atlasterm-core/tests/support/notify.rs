//! Shared helpers for the spec-05 notify acceptance tests (notification policy,
//! routing, tray model).
//!
//! Included with `#[path = "support/notify.rs"] mod support;`. Sessions are built
//! from JSON so the tests only depend on the persisted session schema, and every
//! place where the spec leaves a constructor shape open is wrapped here.
#![allow(dead_code)]

use atlasterm_core::agents::AgentState;
use atlasterm_core::notify::policy::NotificationPolicy;
use atlasterm_core::notify::{FocusContext, NotificationPrefs, NotificationStyle};
use atlasterm_core::session::Session;
use serde_json::{json, Value};

/// A pane in a test session: `(pane_id, agent)`.
pub struct P {
    pub id: &'static str,
    pub agent: Option<A>,
}

/// Agent attached to a test pane.
#[derive(Clone)]
pub struct A {
    pub kind_id: &'static str,
    pub display_name: &'static str,
    pub state: AgentState,
    pub since: u64,
    pub reason: &'static str,
}

pub fn agent(kind_id: &'static str, display_name: &'static str, state: AgentState) -> A {
    A { kind_id, display_name, state, since: 0, reason: "" }
}

pub fn pane(id: &'static str, agent: Option<A>) -> P {
    P { id, agent }
}

/// A section: `(section_id, name, tabs)`, each tab `(tab_id, title, panes)`.
pub struct S {
    pub id: &'static str,
    pub name: &'static str,
    pub tabs: Vec<T>,
}

pub struct T {
    pub id: &'static str,
    pub title: Option<&'static str>,
    pub panes: Vec<P>,
}

fn state_str(s: AgentState) -> Value {
    serde_json::to_value(s).unwrap()
}

fn pane_json(p: &P) -> Value {
    let mut v = json!({
        "id": p.id,
        "cwd": "C:\\work",
        "title": format!("title-{}", p.id),
    });
    if let Some(a) = &p.agent {
        v["agent"] = json!({
            "kindId": a.kind_id,
            "displayName": a.display_name,
            "state": state_str(a.state),
            "sinceEpochMs": a.since,
            "reason": a.reason,
        });
    }
    v
}

fn layout_json(panes: &[P], split_idx: &mut u32) -> Value {
    match panes.len() {
        0 => json!({ "type": "empty", "id": format!("empty-{split_idx}") }),
        1 => json!({ "type": "pane", "pane": pane_json(&panes[0]) }),
        _ => {
            *split_idx += 1;
            let id = format!("split-{split_idx}");
            let first = json!({ "type": "pane", "pane": pane_json(&panes[0]) });
            let second = layout_json(&panes[1..], split_idx);
            json!({
                "type": "split",
                "id": id,
                "axis": "horizontal",
                "ratio": 0.5,
                "first": first,
                "second": second,
            })
        }
    }
}

/// Builds a session. The first section is focused, each section selects its first
/// tab, and each tab focuses its first pane.
pub fn session(sections: Vec<S>) -> Session {
    let mut split_idx = 0;
    let workspaces: Vec<Value> = sections
        .iter()
        .map(|s| {
            let tabs: Vec<Value> = s
                .tabs
                .iter()
                .map(|t| {
                    let mut tv = json!({
                        "id": t.id,
                        "layout": layout_json(&t.panes, &mut split_idx),
                        "focusedPaneId": t.panes.first().map(|p| p.id),
                    });
                    if let Some(title) = t.title {
                        tv["title"] = json!(title);
                    }
                    tv
                })
                .collect();
            json!({
                "id": s.id,
                "name": s.name,
                "root": "C:\\work",
                "tabs": tabs,
                "selectedTabId": s.tabs.first().map(|t| t.id),
            })
        })
        .collect();
    let v = json!({
        "v": 2,
        "workspaces": workspaces,
        "focusedWorkspaceId": sections.first().map(|s| s.id),
    });
    serde_json::from_value(v).expect("valid session json")
}

/// One section ("Section A") with one tab holding the given panes.
pub fn one_section(panes: Vec<P>) -> Session {
    session(vec![S {
        id: "ws-a",
        name: "Section A",
        tabs: vec![T { id: "tab-a", title: Some("main"), panes }],
    }])
}

/// One section with a single pane `p1` (plus a filler pane `p0` that is focused,
/// so `p1` is *not* the focused pane) whose agent has the given state.
pub fn single(state: Option<AgentState>) -> Session {
    one_section(vec![
        pane("p0", None),
        pane("p1", state.map(|s| agent("claude", "Claude Code", s))),
    ])
}

/// Same as [`single`] but `p1` is the focused pane.
pub fn single_focused(state: Option<AgentState>) -> Session {
    one_section(vec![
        pane("p1", state.map(|s| agent("claude", "Claude Code", s))),
        pane("p0", None),
    ])
}

pub fn prefs() -> NotificationPrefs {
    NotificationPrefs {
        notify_blocked: true,
        notify_done: true,
        style: NotificationStyle::Auto,
        delay_ms: 0,
        sound_enabled: true,
        sound_muted_agents: Vec::new(),
    }
}

pub fn prefs_delay(delay_ms: u64) -> NotificationPrefs {
    NotificationPrefs { delay_ms, ..prefs() }
}

/// Main window active, focused pane `p0` (not the pane under test).
pub fn active_elsewhere() -> FocusContext {
    FocusContext { window_active: true, focused_pane_id: Some("p0".to_string()) }
}

/// Main window active with the given pane focused.
pub fn active_on(pane_id: &str) -> FocusContext {
    FocusContext { window_active: true, focused_pane_id: Some(pane_id.to_string()) }
}

/// Main window inactive; the given pane is still the focused pane.
pub fn inactive_on(pane_id: &str) -> FocusContext {
    FocusContext { window_active: false, focused_pane_id: Some(pane_id.to_string()) }
}

pub fn policy() -> NotificationPolicy {
    NotificationPolicy::default()
}

/// Default test prefs (zero delay) with an in-place tweak.
pub fn prefs_with(f: impl FnOnce(&mut NotificationPrefs)) -> NotificationPrefs {
    let mut p = prefs();
    f(&mut p);
    p
}
