//! Acceptance tests for `notify::tray_model` (spec 05, requirement A.4, criterion 3).
//!
//! Run with `cargo test -p atlasterm-core --test tray_model`.

#[path = "support/notify.rs"]
mod support;

use atlasterm_core::agents::AgentState;
use atlasterm_core::notify::tray_model::{
    build_tray_menu, main_window_title, summarize, tooltip, tray_left_click, TrayClickAction,
    TrayCommand, TrayEntry,
};
use support::*;

use AgentState::{Blocked, Done, Idle, Unknown, Working};

fn ag(name: &'static str, state: AgentState, since: u64) -> Option<A> {
    let mut a = agent("kind", name, state);
    a.since = since;
    Some(a)
}

/// Session with the given counts of agents per state (all in "Section A").
fn counts(blocked: usize, done: usize, working: usize, idle: usize, unknown: usize) -> support::S {
    const IDS: [&str; 40] = [
        "c00", "c01", "c02", "c03", "c04", "c05", "c06", "c07", "c08", "c09", "c10", "c11",
        "c12", "c13", "c14", "c15", "c16", "c17", "c18", "c19", "c20", "c21", "c22", "c23",
        "c24", "c25", "c26", "c27", "c28", "c29", "c30", "c31", "c32", "c33", "c34", "c35",
        "c36", "c37", "c38", "c39",
    ];
    let mut panes = vec![pane("plain", None)];
    let mut i = 0;
    for (state, n) in [(Blocked, blocked), (Done, done), (Working, working), (Idle, idle), (Unknown, unknown)] {
        for _ in 0..n {
            panes.push(pane(IDS[i], ag("Agent X", state, i as u64)));
            i += 1;
        }
    }
    S { id: "ws-a", name: "Section A", tabs: vec![T { id: "tab-a", title: None, panes }] }
}

// -- summary & tooltip -------------------------------------------------------

#[test]
fn summarize_counts_agent_panes_and_ignores_unknown() {
    let s = session(vec![counts(2, 3, 4, 5, 6)]);
    let sum = summarize(&s);
    assert_eq!(sum.blocked, 2);
    assert_eq!(sum.done, 3);
    assert_eq!(sum.working, 4);
    assert_eq!(sum.idle, 5);
}

#[test]
fn tooltip_idle() {
    assert_eq!(tooltip(&summarize(&session(vec![counts(0, 0, 0, 0, 0)]))), "AtlasTerm — idle");
    // Idle and Unknown agents alone still read as idle.
    assert_eq!(tooltip(&summarize(&session(vec![counts(0, 0, 0, 3, 2)]))), "AtlasTerm — idle");
    // An empty session too.
    assert_eq!(tooltip(&summarize(&session(vec![]))), "AtlasTerm — idle");
}

#[test]
fn tooltip_lists_nonzero_counts() {
    assert_eq!(
        tooltip(&summarize(&session(vec![counts(1, 0, 2, 0, 0)]))),
        "AtlasTerm — 1 blocked · 2 working"
    );
    assert_eq!(tooltip(&summarize(&session(vec![counts(0, 3, 0, 1, 0)]))), "AtlasTerm — 3 done");
    assert_eq!(
        tooltip(&summarize(&session(vec![counts(4, 5, 6, 7, 1)]))),
        "AtlasTerm — 4 blocked · 5 done · 6 working"
    );
}

// -- menu ----------------------------------------------------------------------

fn entry_desc(e: &TrayEntry) -> String {
    match e {
        TrayEntry::Info(s) => format!("info:{s}"),
        TrayEntry::Separator => "sep".to_string(),
        TrayEntry::Agent { id, label } => format!("agent:{id}|{label}"),
        TrayEntry::Action { id, label, enabled } => format!("action:{id}|{label}|{enabled}"),
    }
}

#[test]
fn menu_order_and_worst_first_capped_at_10() {
    // Two sections; agents interleaved so sort order is not insertion order.
    let s = session(vec![
        S {
            id: "ws-a",
            name: "Section A",
            tabs: vec![T {
                id: "ta",
                title: None,
                panes: vec![
                    pane("w1", ag("Codex", Working, 5)),
                    pane("b2", ag("Claude Code", Blocked, 200)),
                    pane("i1", ag("Aider", Idle, 1)),
                    pane("d1", ag("Gemini", Done, 300)),
                    pane("u1", ag("Mystery", Unknown, 0)),
                    pane("x1", None),
                    pane("w2", ag("Codex", Working, 1)),
                ],
            }],
        },
        S {
            id: "ws-b",
            name: "Section B",
            tabs: vec![
                T {
                    id: "tb1",
                    title: None,
                    panes: vec![
                        pane("b1", ag("Claude Code", Blocked, 100)),
                        pane("d3", ag("Gemini", Done, 100)),
                        pane("w3", ag("Codex", Working, 9)),
                    ],
                },
                T {
                    id: "tb2",
                    title: None,
                    panes: vec![
                        pane("d2", ag("Gemini", Done, 100)),
                        pane("b0", ag("Claude Code", Blocked, 200)),
                        pane("w4", ag("Codex", Working, 7)),
                        pane("i2", ag("Aider", Idle, 0)),
                    ],
                },
            ],
        },
    ]);
    // 3 blocked, 3 done, 4 working, 2 idle = 12 candidates; cap at 10 drops both idle.
    let got: Vec<String> = build_tray_menu(&s).iter().map(entry_desc).collect();
    let want: Vec<String> = [
        "info:3 blocked · 3 done · 4 working",
        "sep",
        "agent:agent:b1|Blocked · Claude Code — Section B",
        // same since (200): tie broken by pane id, b0 < b2
        "agent:agent:b0|Blocked · Claude Code — Section B",
        "agent:agent:b2|Blocked · Claude Code — Section A",
        // same since (100): d2 < d3
        "agent:agent:d2|Done · Gemini — Section B",
        "agent:agent:d3|Done · Gemini — Section B",
        "agent:agent:d1|Done · Gemini — Section A",
        "agent:agent:w2|Working · Codex — Section A",
        "agent:agent:w1|Working · Codex — Section A",
        "agent:agent:w4|Working · Codex — Section B",
        "agent:agent:w3|Working · Codex — Section B",
        "action:next-blocked|Jump to Next Blocked|true",
        "sep",
        "action:new-agent|New Agent…|true",
        "action:open|Open AtlasTerm|true",
        "action:settings|Settings…|true",
        "action:quit|Quit AtlasTerm|true",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(got, want);
}

#[test]
fn menu_lists_idle_agents_when_room() {
    let s = session(vec![S {
        id: "ws-a",
        name: "Main",
        tabs: vec![T {
            id: "t",
            title: None,
            panes: vec![pane("i1", ag("Aider", Idle, 0)), pane("w1", ag("Codex", Working, 0))],
        }],
    }]);
    let got: Vec<String> = build_tray_menu(&s).iter().map(entry_desc).collect();
    assert_eq!(got[0], "info:0 blocked · 0 done · 1 working");
    assert_eq!(got[1], "sep");
    assert_eq!(got[2], "agent:agent:w1|Working · Codex — Main");
    assert_eq!(got[3], "agent:agent:i1|Idle · Aider — Main");
    assert_eq!(got[4], "action:next-blocked|Jump to Next Blocked|false");
    assert_eq!(got.len(), 10);
}

#[test]
fn menu_caps_agents_at_10() {
    let s = session(vec![counts(12, 0, 0, 0, 0)]);
    let menu = build_tray_menu(&s);
    let agents = menu.iter().filter(|e| matches!(e, TrayEntry::Agent { .. })).count();
    assert_eq!(agents, 10);
    assert_eq!(menu.len(), 2 + 10 + 1 + 1 + 4);
}

fn next_blocked_enabled(menu: &[TrayEntry]) -> bool {
    menu.iter()
        .find_map(|e| match e {
            TrayEntry::Action { id, enabled, .. } if id == "next-blocked" => Some(*enabled),
            _ => None,
        })
        .expect("next-blocked entry present")
}

#[test]
fn next_blocked_enabled_only_when_blocked() {
    assert!(!next_blocked_enabled(&build_tray_menu(&session(vec![counts(0, 2, 2, 2, 1)]))));
    assert!(next_blocked_enabled(&build_tray_menu(&session(vec![counts(1, 0, 0, 0, 0)]))));
    assert!(!next_blocked_enabled(&build_tray_menu(&session(vec![]))));
    // Quit is always enabled.
    let menu = build_tray_menu(&session(vec![]));
    assert!(menu.iter().any(|e| matches!(e, TrayEntry::Action { id, enabled: true, .. } if id == "quit")));
    // Empty session: info, sep, next-blocked, sep, 4 actions.
    assert_eq!(menu.len(), 8);
    assert!(matches!(&menu[0], TrayEntry::Info(s) if s == "0 blocked · 0 done · 0 working"));
}

#[test]
fn menu_id_round_trip() {
    assert!(matches!(TrayCommand::from_menu_id("agent:p-123"), Some(TrayCommand::Agent(id)) if id == "p-123"));
    assert!(matches!(TrayCommand::from_menu_id("next-blocked"), Some(TrayCommand::NextBlocked)));
    assert!(matches!(TrayCommand::from_menu_id("new-agent"), Some(TrayCommand::NewAgent)));
    assert!(matches!(TrayCommand::from_menu_id("open"), Some(TrayCommand::Open)));
    assert!(matches!(TrayCommand::from_menu_id("settings"), Some(TrayCommand::Settings)));
    assert!(matches!(TrayCommand::from_menu_id("quit"), Some(TrayCommand::Quit)));
    assert!(TrayCommand::from_menu_id("bogus").is_none());
    assert!(TrayCommand::from_menu_id("").is_none());

    // Every clickable id the menu builds parses back.
    let s = session(vec![counts(2, 1, 1, 1, 0)]);
    for e in build_tray_menu(&s) {
        match e {
            TrayEntry::Agent { id, .. } => {
                let pane_id = id.strip_prefix("agent:").expect("agent: prefix").to_string();
                assert!(
                    matches!(TrayCommand::from_menu_id(&id), Some(TrayCommand::Agent(p)) if p == pane_id),
                    "{id}"
                );
            }
            TrayEntry::Action { id, .. } => {
                assert!(TrayCommand::from_menu_id(&id).is_some(), "{id}");
            }
            _ => {}
        }
    }
}

#[test]
fn left_click_action() {
    assert!(matches!(tray_left_click(true, 1), TrayClickAction::JumpToNextBlocked));
    assert!(matches!(tray_left_click(true, 5), TrayClickAction::JumpToNextBlocked));
    assert!(matches!(tray_left_click(true, 0), TrayClickAction::RestoreWindow));
    assert!(matches!(tray_left_click(false, 3), TrayClickAction::RestoreWindow));
    assert!(matches!(tray_left_click(false, 0), TrayClickAction::RestoreWindow));
}

// -- window title ------------------------------------------------------------

#[test]
fn window_title_blocked_prefix() {
    let s = session(vec![S {
        id: "ws-a",
        name: "Section A",
        tabs: vec![T { id: "t", title: Some("build"), panes: vec![pane("p1", None)] }],
    }]);
    assert_eq!(main_window_title(&s, 0), "AtlasTerm — build");
    assert_eq!(main_window_title(&s, 2), "[\u{25CF} 2] AtlasTerm — build");
    assert_eq!(main_window_title(&s, 1), "[● 1] AtlasTerm — build");
}

#[test]
fn window_title_falls_back_to_section_then_app_name() {
    let no_tabs = session(vec![S { id: "ws-a", name: "Section A", tabs: vec![] }]);
    assert_eq!(main_window_title(&no_tabs, 0), "AtlasTerm — Section A");
    let empty = session(vec![]);
    assert_eq!(main_window_title(&empty, 0), "AtlasTerm — AtlasTerm");
    assert_eq!(main_window_title(&empty, 3), "[● 3] AtlasTerm — AtlasTerm");
}

#[test]
fn window_title_uses_selected_tab_display_title() {
    let s = session(vec![S {
        id: "ws-a",
        name: "Section A",
        tabs: vec![
            T { id: "t1", title: Some("first"), panes: vec![pane("p1", None)] },
            T { id: "t2", title: Some("second"), panes: vec![pane("p2", None)] },
        ],
    }]);
    let label = s.workspaces[0].tabs[0].display_title();
    assert_eq!(main_window_title(&s, 0), format!("AtlasTerm — {label}"));
    assert_eq!(label, "first");
}
