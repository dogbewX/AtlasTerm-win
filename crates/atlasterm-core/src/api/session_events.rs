//! Converts a session transition into API events.

use std::collections::HashMap;

use serde_json::{json, Value};

use super::wire::ApiEvent;
use crate::session::{Pane, Session, Tab, Workspace};

fn tab_map(s: &Session) -> HashMap<&str, (&Tab, &Workspace)> {
    s.workspaces
        .iter()
        .flat_map(|w| w.tabs.iter().map(move |t| (t.id.as_str(), (t, w))))
        .collect()
}

fn pane_map(s: &Session) -> HashMap<&str, &Pane> {
    s.workspaces
        .iter()
        .flat_map(|w| w.tabs.iter())
        .flat_map(|t| t.layout.panes())
        .map(|p| (p.id.as_str(), p))
        .collect()
}

fn ws_id(s: &Session, id: &str) -> String {
    s.public_id_of_workspace(id).unwrap_or_default()
}
fn tab_id(s: &Session, id: &str) -> String {
    s.public_id_of_tab(id).unwrap_or_default()
}
fn pane_id(s: &Session, id: &str) -> String {
    s.public_id_of_pane(id).unwrap_or_default()
}

fn focused_pane(s: &Session) -> Option<&str> {
    let ws = s
        .focused_workspace_id
        .as_deref()
        .and_then(|id| s.workspaces.iter().find(|w| w.id == id))?;
    let tab = ws
        .selected_tab_id
        .as_deref()
        .and_then(|id| ws.tabs.iter().find(|t| t.id == id))?;
    tab.focused_pane_id.as_deref()
}

/// Public IDs of a tab followed by its panes in layout order.
fn tab_ids(s: &Session, tab: &Tab) -> Value {
    let mut ids = vec![tab_id(s, &tab.id)];
    ids.extend(tab.layout.panes().iter().map(|p| pane_id(s, &p.id)));
    json!(ids)
}

fn push(ev: &mut Vec<ApiEvent>, name: &str, data: Value) {
    ev.push(ApiEvent::new(name, data));
}

/// Computes events describing `old` -> `new`. Payloads use public IDs only.
pub fn diff_session_events(old: &Session, new: &Session) -> Vec<ApiEvent> {
    let mut ev = Vec::new();

    for w in &new.workspaces {
        match old.workspaces.iter().find(|o| o.id == w.id) {
            None => push(
                &mut ev,
                "workspace.created",
                json!({"workspace": ws_id(new, &w.id), "name": w.name}),
            ),
            Some(o) if o.name != w.name => push(
                &mut ev,
                "workspace.renamed",
                json!({"workspace": ws_id(new, &w.id), "name": w.name}),
            ),
            _ => {}
        }
    }
    for w in &old.workspaces {
        if !new.workspaces.iter().any(|n| n.id == w.id) {
            push(
                &mut ev,
                "workspace.closed",
                json!({"workspace": ws_id(old, &w.id)}),
            );
        }
    }
    if old.focused_workspace_id != new.focused_workspace_id {
        if let Some(p) = new
            .focused_workspace_id
            .as_deref()
            .and_then(|id| new.public_id_of_workspace(id))
        {
            push(&mut ev, "workspace.focused", json!({"workspace": p}));
        }
    }

    let (old_tabs, new_tabs) = (tab_map(old), tab_map(new));
    for w in &new.workspaces {
        for t in &w.tabs {
            if !old_tabs.contains_key(t.id.as_str()) {
                push(
                    &mut ev,
                    "tab.created",
                    json!({"tab": tab_id(new, &t.id), "workspace": ws_id(new, &w.id)}),
                );
            }
        }
    }
    for w in &old.workspaces {
        for t in &w.tabs {
            if !new_tabs.contains_key(t.id.as_str()) {
                push(
                    &mut ev,
                    "tab.closed",
                    json!({"tab": tab_id(old, &t.id), "workspace": ws_id(old, &w.id)}),
                );
            }
        }
    }
    for w in &new.workspaces {
        for t in &w.tabs {
            let Some((ot, ow)) = old_tabs.get(t.id.as_str()) else {
                continue;
            };
            if ow.id != w.id {
                push(
                    &mut ev,
                    "tab.moved",
                    json!({
                        "tab": tab_id(new, &t.id),
                        "from": ws_id(old, &ow.id),
                        "to": ws_id(new, &w.id),
                        "old_ids": tab_ids(old, ot),
                        "new_ids": tab_ids(new, t),
                    }),
                );
            }
            if ot.title != t.title {
                push(
                    &mut ev,
                    "tab.renamed",
                    json!({"tab": tab_id(new, &t.id), "title": t.title}),
                );
            }
            if ot.layout != t.layout {
                push(
                    &mut ev,
                    "layout.updated",
                    json!({"tab": tab_id(new, &t.id), "workspace": ws_id(new, &w.id)}),
                );
            }
        }
        let selected_changed = old
            .workspaces
            .iter()
            .find(|o| o.id == w.id)
            .is_some_and(|o| o.selected_tab_id != w.selected_tab_id);
        if selected_changed {
            if let Some(tp) = w
                .selected_tab_id
                .as_deref()
                .and_then(|sel| new.public_id_of_tab(sel))
            {
                push(
                    &mut ev,
                    "tab.focused",
                    json!({"tab": tp, "workspace": ws_id(new, &w.id)}),
                );
            }
        }
    }

    let (old_panes, new_panes) = (pane_map(old), pane_map(new));
    for p in new.workspaces.iter().flat_map(|w| &w.tabs).flat_map(|t| t.layout.panes()) {
        if !old_panes.contains_key(p.id.as_str()) {
            push(&mut ev, "pane.created", json!({"pane": pane_id(new, &p.id)}));
        }
    }
    for p in old.workspaces.iter().flat_map(|w| &w.tabs).flat_map(|t| t.layout.panes()) {
        if !new_panes.contains_key(p.id.as_str()) {
            push(&mut ev, "pane.closed", json!({"pane": pane_id(old, &p.id)}));
        }
    }
    let nf = focused_pane(new);
    if focused_pane(old) != nf {
        if let Some(p) = nf.and_then(|id| new.public_id_of_pane(id)) {
            push(&mut ev, "pane.focused", json!({"pane": p}));
        }
    }
    for p in new.workspaces.iter().flat_map(|w| &w.tabs).flat_map(|t| t.layout.panes()) {
        let Some(op) = old_panes.get(p.id.as_str()) else {
            continue;
        };
        let (a, name) = match (&op.agent, &p.agent) {
            (None, Some(a)) => (a, "pane.agent_detected"),
            (Some(x), Some(y)) if x.state != y.state => (y, "pane.agent_status_changed"),
            _ => continue,
        };
        let state = serde_json::to_value(a.state).unwrap_or(Value::Null);
        push(
            &mut ev,
            name,
            json!({"pane": pane_id(new, &p.id), "agent": a.kind_id, "state": state}),
        );
    }
    ev
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::git::{GitProbe, GitWorktreeInfo};
    use crate::session::{PaneShellSpec, SessionModel};

    struct FakeGitProbe;
    impl GitProbe for FakeGitProbe {
        fn probe(&self, folder: &str) -> GitWorktreeInfo {
            GitWorktreeInfo {
                repo_root: Some(folder.to_string()),
                is_worktree: false,
                branch: Some("main".to_string()),
            }
        }
    }

    #[test]
    fn move_tab_renumbers() {
        let mut model = SessionModel::fresh(
            r"C:\Workspace\AtlasTerm",
            PaneShellSpec::default(),
            Arc::new(FakeGitProbe),
        );
        let w1 = model.session().workspaces[0].id.clone();
        let tab = model
            .add_tab(Some(&w1), None, PaneShellSpec::default())
            .created_id
            .unwrap();
        let w2 = model.create_section("Two", None).created_id.unwrap();

        let old = model.snapshot();
        assert_eq!(old.public_id_of_tab(&tab).as_deref(), Some("w1:t2"));
        assert!(model.move_tab(&tab, &w2));
        let new = model.snapshot();
        assert_eq!(new.public_id_of_tab(&tab).as_deref(), Some("w2:t1"));

        let events = diff_session_events(&old, &new);
        let moved = events
            .iter()
            .find(|e| e.event == "tab.moved")
            .expect("tab.moved emitted");
        let ids = |k: &str| -> Vec<String> {
            moved.data[k]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect()
        };
        let (old_ids, new_ids) = (ids("old_ids"), ids("new_ids"));
        assert_eq!(old_ids.len(), new_ids.len());
        assert_eq!(old_ids[0], "w1:t2");
        assert_eq!(new_ids[0], "w2:t1");
        assert!(old_ids[1..].iter().all(|i| i.starts_with("w1:p")));
        assert!(new_ids[1..].iter().all(|i| i.starts_with("w2:p")));
        assert_eq!(moved.data["from"], "w1");
        assert_eq!(moved.data["to"], "w2");
    }
}
