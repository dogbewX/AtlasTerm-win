//! Acceptance tests for `notify::policy` and `notify::routing` (spec 05, requirements
//! A.1–A.3, criteria 1 and 2).
//!
//! Run with `cargo test -p atlasterm-core --test notification_policy`.

#[path = "support/notify.rs"]
mod support;

use atlasterm_core::agents::AgentState;
use atlasterm_core::notify::routing::{effective_sound, route};
use atlasterm_core::notify::{
    AgentNotification, NotificationSound, NotificationStyle, COALESCE_WINDOW_MS,
    DEFAULT_DELAY_MS, MAX_DELAY_MS,
};
use support::*;

use AgentState::{Blocked, Done, Idle, Working};

fn assert_none(out: &[AgentNotification], ctx: &str) {
    assert!(out.is_empty(), "{ctx}: expected no notifications, got {}", out.len());
}

fn assert_one<'a>(out: &'a [AgentNotification], ctx: &str) -> &'a AgentNotification {
    assert_eq!(out.len(), 1, "{ctx}: expected exactly one notification");
    &out[0]
}

// -- constants -------------------------------------------------------------

#[test]
fn constants_match_spec() {
    assert_eq!(COALESCE_WINDOW_MS, 10_000);
    assert_eq!(DEFAULT_DELAY_MS, 1_500);
    assert_eq!(MAX_DELAY_MS, 10_000);
}

#[test]
fn notification_style_serde_snake_case_default_auto() {
    assert!(matches!(NotificationStyle::default(), NotificationStyle::Auto));
    for (style, s) in [
        (NotificationStyle::Auto, "auto"),
        (NotificationStyle::ToastOnly, "toast_only"),
        (NotificationStyle::SystemOnly, "system_only"),
        (NotificationStyle::Both, "both"),
        (NotificationStyle::Off, "off"),
    ] {
        assert_eq!(serde_json::to_value(style).unwrap(), serde_json::json!(s));
        let back: NotificationStyle = serde_json::from_value(serde_json::json!(s)).unwrap();
        assert_eq!(serde_json::to_value(back).unwrap(), serde_json::json!(s));
    }
}

#[test]
fn notification_sound_serde_lowercase() {
    for (sound, s) in [
        (NotificationSound::None, "none"),
        (NotificationSound::Done, "done"),
        (NotificationSound::Request, "request"),
    ] {
        assert_eq!(serde_json::to_value(sound).unwrap(), serde_json::json!(s));
        let back: NotificationSound = serde_json::from_value(serde_json::json!(s)).unwrap();
        assert_eq!(serde_json::to_value(back).unwrap(), serde_json::json!(s));
    }
}

// -- seeding & transitions ---------------------------------------------------

#[test]
fn first_observation_seeds_without_notifying() {
    let mut p = policy();
    let prefs = prefs();
    // A restored Blocked/Done agent must not notify on first sight.
    let s = one_section(vec![
        pane("p0", None),
        pane("p1", Some(agent("claude", "Claude Code", Blocked))),
        pane("p2", Some(agent("codex", "Codex", Done))),
    ]);
    assert_none(&p.observe(&s, &active_elsewhere(), &prefs, 1_000), "first observe");
    // Nothing changes → still nothing, even long after.
    assert_none(&p.observe(&s, &active_elsewhere(), &prefs, 50_000), "steady state");

    // A pane that appears later already Blocked also only seeds.
    let s2 = one_section(vec![
        pane("p0", None),
        pane("p1", Some(agent("claude", "Claude Code", Blocked))),
        pane("p2", Some(agent("codex", "Codex", Done))),
        pane("p3", Some(agent("claude", "Claude Code", Blocked))),
    ]);
    assert_none(&p.observe(&s2, &active_elsewhere(), &prefs, 60_000), "new pane seeds");
}

#[test]
fn unfocused_pane_in_active_window_notifies() {
    let mut p = policy();
    let prefs = prefs();
    assert_none(&p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0), "seed");
    let out = p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 1_000);
    let n = assert_one(&out, "blocked transition");
    assert_eq!(n.pane_id, "p1");
    assert_eq!(n.kind_id, "claude");
    assert_eq!(n.state, Blocked);
    assert!(matches!(n.sound, NotificationSound::Request));
}

#[test]
fn transition_from_no_agent_counts() {
    let mut p = policy();
    let prefs = prefs();
    assert_none(&p.observe(&single(None), &active_elsewhere(), &prefs, 0), "seed no agent");
    let out = p.observe(&single(Some(Done)), &active_elsewhere(), &prefs, 1_000);
    let n = assert_one(&out, "none → done");
    assert_eq!(n.state, Done);
    assert!(matches!(n.sound, NotificationSound::Done));
}

#[test]
fn blocked_to_done_notifies_done() {
    let mut p = policy();
    let prefs = prefs();
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    assert_one(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 1_000), "blocked");
    // Done arrives well outside the coalesce window.
    let out = p.observe(&single(Some(Done)), &active_elsewhere(), &prefs, 20_000);
    assert_eq!(assert_one(&out, "done").state, Done);
}

#[test]
fn staying_in_state_does_not_renotify() {
    let mut p = policy();
    let prefs = prefs();
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    assert_one(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 1_000), "first");
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 30_000), "same");
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 60_000), "same");
}

#[test]
fn working_and_idle_transitions_never_notify() {
    let mut p = policy();
    let prefs = prefs();
    p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 0);
    assert_none(&p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 20_000), "working");
    assert_none(&p.observe(&single(Some(Idle)), &active_elsewhere(), &prefs, 40_000), "idle");
    assert_none(&p.observe(&single(None), &active_elsewhere(), &prefs, 60_000), "no agent");
}

// -- focus suppression -------------------------------------------------------

#[test]
fn focused_pane_in_active_window_is_suppressed() {
    let mut p = policy();
    let prefs = prefs();
    p.observe(&single_focused(Some(Working)), &active_on("p1"), &prefs, 0);
    assert_none(
        &p.observe(&single_focused(Some(Blocked)), &active_on("p1"), &prefs, 1_000),
        "focused + active blocked",
    );
    // Dropped, not deferred: losing focus later does not resurrect it.
    assert_none(
        &p.observe(&single_focused(Some(Blocked)), &inactive_on("p1"), &prefs, 30_000),
        "later unfocus",
    );
}

#[test]
fn inactive_window_notifies_even_for_focused_pane() {
    let mut p = policy();
    let prefs = prefs();
    p.observe(&single_focused(Some(Working)), &inactive_on("p1"), &prefs, 0);
    let out = p.observe(&single_focused(Some(Blocked)), &inactive_on("p1"), &prefs, 1_000);
    assert_eq!(assert_one(&out, "inactive window").pane_id, "p1");
}

#[test]
fn focus_before_delay_suppresses() {
    let mut p = policy();
    let prefs = prefs_delay(1_500);
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 1_000), "pending");
    // User focuses the pane before it is due → pending dropped.
    assert_none(&p.observe(&single(Some(Blocked)), &active_on("p1"), &prefs, 1_500), "focused");
    // Focus moves away again; due time passes; nothing fires.
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 2_500), "due");
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 30_000), "later");
}

#[test]
fn focus_at_fire_time_suppresses() {
    let mut p = policy();
    let prefs = prefs_delay(1_500);
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 1_000), "pending");
    // First observe at/after due time has the pane focused in the active window.
    assert_none(&p.observe(&single(Some(Blocked)), &active_on("p1"), &prefs, 2_600), "fire time");
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 30_000), "later");
}

// -- delay -----------------------------------------------------------------

#[test]
fn zero_delay_fires_immediately() {
    let mut p = policy();
    let prefs = prefs_delay(0);
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    let out = p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 1_000);
    assert_one(&out, "zero delay same observe");
}

#[test]
fn delay_defers_until_due() {
    let mut p = policy();
    let prefs = prefs_delay(1_500);
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 1_000), "t");
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 2_499), "t+1499");
    let out = p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 2_500);
    assert_eq!(assert_one(&out, "t+1500").pane_id, "p1");
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 3_000), "once");
}

#[test]
fn delay_is_capped_at_max() {
    let mut p = policy();
    let prefs = prefs_delay(99_999);
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    assert_none(&p.observe(&single(Some(Done)), &active_elsewhere(), &prefs, 1_000), "t");
    assert_none(&p.observe(&single(Some(Done)), &active_elsewhere(), &prefs, 10_999), "before");
    let out = p.observe(&single(Some(Done)), &active_elsewhere(), &prefs, 11_000);
    assert_one(&out, "capped at MAX_DELAY_MS");
}

#[test]
fn flip_back_before_delay_suppresses() {
    let mut p = policy();
    let prefs = prefs_delay(1_500);
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 1_000), "pending");
    // Agent resumes work before the delay elapses → dropped.
    assert_none(&p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 1_500), "flip");
    assert_none(&p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 2_600), "due");
    assert_none(&p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 30_000), "later");
}

#[test]
fn removed_pane_drops_pending_and_reseeds() {
    let mut p = policy();
    let prefs = prefs_delay(1_500);
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 1_000), "pending");
    let gone = one_section(vec![pane("p0", None)]);
    assert_none(&p.observe(&gone, &active_elsewhere(), &prefs, 1_200), "removed");
    // Pane id comes back already Blocked: it is forgotten, so it only seeds.
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 2_600), "reseed");
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 30_000), "later");
}

// -- coalescing ----------------------------------------------------------------

#[test]
fn coalesces_within_10s_per_pane() {
    let mut p = policy();
    let prefs = prefs_delay(0);
    let s2 = |a: AgentState, b: AgentState| {
        one_section(vec![
            pane("p0", None),
            pane("p1", Some(agent("claude", "Claude Code", a))),
            pane("p2", Some(agent("codex", "Codex", b))),
        ])
    };
    p.observe(&s2(Working, Working), &active_elsewhere(), &prefs, 0);
    assert_one(&p.observe(&s2(Blocked, Working), &active_elsewhere(), &prefs, 1_000), "p1 first");
    p.observe(&s2(Working, Working), &active_elsewhere(), &prefs, 2_000);
    // Same pane again within 10 s → dropped.
    assert_none(&p.observe(&s2(Done, Working), &active_elsewhere(), &prefs, 3_000), "p1 coalesced");
    // Dropped, not deferred.
    assert_none(&p.observe(&s2(Done, Working), &active_elsewhere(), &prefs, 15_000), "not deferred");
    // Coalescing is per pane: another pane still notifies.
    let out = p.observe(&s2(Done, Blocked), &active_elsewhere(), &prefs, 15_500);
    assert_eq!(assert_one(&out, "p2 independent").pane_id, "p2");
}

#[test]
fn notifies_again_after_10s() {
    let mut p = policy();
    let prefs = prefs_delay(0);
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    assert_one(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 1_000), "first");
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 5_000);
    // Exactly COALESCE_WINDOW_MS later is no longer "less than" the window.
    let out = p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 11_000);
    assert_one(&out, "after 10 s");
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 12_000);
    let out = p.observe(&single(Some(Done)), &active_elsewhere(), &prefs, 25_000);
    assert_one(&out, "well after 10 s");
}

// -- prefs gating --------------------------------------------------------------

#[test]
fn notify_blocked_false_skips_blocked() {
    let mut p = policy();
    let prefs = prefs_with(|x| x.notify_blocked = false);
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    assert_none(&p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 1_000), "blocked");
    // Done still notifies.
    let out = p.observe(&single(Some(Done)), &active_elsewhere(), &prefs, 2_000);
    assert_eq!(assert_one(&out, "done allowed").state, Done);
}

#[test]
fn notify_done_false_skips_done() {
    let mut p = policy();
    let prefs = prefs_with(|x| x.notify_done = false);
    p.observe(&single(Some(Working)), &active_elsewhere(), &prefs, 0);
    assert_none(&p.observe(&single(Some(Done)), &active_elsewhere(), &prefs, 1_000), "done");
    let out = p.observe(&single(Some(Blocked)), &active_elsewhere(), &prefs, 2_000);
    assert_eq!(assert_one(&out, "blocked allowed").state, Blocked);
}

#[test]
fn style_off_never_notifies() {
    let mut p = policy();
    let prefs = prefs_with(|x| x.style = NotificationStyle::Off);
    p.observe(&single(Some(Working)), &inactive_on("p0"), &prefs, 0);
    assert_none(&p.observe(&single(Some(Blocked)), &inactive_on("p0"), &prefs, 1_000), "blocked");
    p.observe(&single(Some(Working)), &inactive_on("p0"), &prefs, 20_000);
    assert_none(&p.observe(&single(Some(Done)), &inactive_on("p0"), &prefs, 40_000), "done");
    assert_none(&p.observe(&single(Some(Done)), &inactive_on("p0"), &prefs, 80_000), "later");
}

// -- text ------------------------------------------------------------------------

fn fire_for(a: support::A, section: &'static str) -> AgentNotification {
    let mut p = policy();
    let prefs = prefs();
    let mut working = a.clone();
    working.state = Working;
    let build = |agent: support::A| {
        session(vec![
            S { id: "ws-x", name: "Other", tabs: vec![T { id: "tx", title: None, panes: vec![pane("p0", None)] }] },
            S { id: "ws-y", name: section, tabs: vec![T { id: "ty", title: None, panes: vec![pane("p9", Some(agent))] }] },
        ])
    };
    p.observe(&build(working), &active_elsewhere(), &prefs, 0);
    let mut out = p.observe(&build(a), &active_elsewhere(), &prefs, 1_000);
    assert_eq!(out.len(), 1, "expected one notification");
    out.remove(0)
}

#[test]
fn title_and_body_format() {
    let mut a = agent("claude", "Claude Code", Blocked);
    a.reason = "Approve edit to main.rs?";
    let n = fire_for(a, "Backend");
    assert_eq!(n.pane_id, "p9");
    assert_eq!(n.title, "Claude Code needs you");
    assert_eq!(n.body, "Backend · Approve edit to main.rs?");
    assert!(matches!(n.sound, NotificationSound::Request));

    let n = fire_for(agent("codex", "Codex", Done), "Backend");
    assert_eq!(n.title, "Codex finished");
    assert_eq!(n.body, "Backend");
    assert!(matches!(n.sound, NotificationSound::Done));

    // Empty display name falls back to kind_id.
    let n = fire_for(agent("gemini", "", Done), "Frontend");
    assert_eq!(n.title, "gemini finished");
    assert_eq!(n.kind_id, "gemini");

    // Both empty → "Agent".
    let n = fire_for(agent("", "", Blocked), "Frontend");
    assert_eq!(n.title, "Agent needs you");
    assert_eq!(n.body, "Frontend");
}

// -- routing -----------------------------------------------------------------

#[test]
fn route_matrix_for_every_style() {
    use NotificationStyle::*;
    let cases = [
        (Auto, true, true, false),
        (Auto, false, false, true),
        (ToastOnly, true, true, false),
        (ToastOnly, false, true, false),
        (SystemOnly, true, false, true),
        (SystemOnly, false, false, true),
        (Both, true, true, true),
        (Both, false, true, true),
        (Off, true, false, false),
        (Off, false, false, false),
    ];
    for (style, active, in_app, system) in cases {
        let label = format!("{:?} active={active}", serde_json::to_value(style).unwrap());
        let c = route(style, active);
        assert_eq!(c.in_app, in_app, "{label}: in_app");
        assert_eq!(c.system, system, "{label}: system");
    }
}

fn sound_str(s: NotificationSound) -> String {
    serde_json::to_value(s).unwrap().as_str().unwrap().to_string()
}

#[test]
fn passes_requested_sound_when_nothing_gates() {
    let p = prefs();
    assert_eq!(sound_str(effective_sound(NotificationSound::Done, &p, Some("claude"), None)), "done");
    assert_eq!(sound_str(effective_sound(NotificationSound::Request, &p, None, None)), "request");
    assert_eq!(sound_str(effective_sound(NotificationSound::None, &p, Some("claude"), None)), "none");
}

#[test]
fn muted_agent_kind_has_no_sound() {
    let p = prefs_with(|x| {
        x.sound_muted_agents = vec!["claude".to_string(), "Codex".to_string()]
    });
    assert_eq!(sound_str(effective_sound(NotificationSound::Request, &p, Some("claude"), None)), "none");
    // Case-insensitive both ways.
    assert_eq!(sound_str(effective_sound(NotificationSound::Done, &p, Some("CLAUDE"), None)), "none");
    assert_eq!(sound_str(effective_sound(NotificationSound::Done, &p, Some("codex"), None)), "none");
    // Unmuted kinds and kind-less requests are unaffected.
    assert_eq!(sound_str(effective_sound(NotificationSound::Done, &p, Some("gemini"), None)), "done");
    assert_eq!(sound_str(effective_sound(NotificationSound::Request, &p, None, None)), "request");
}

#[test]
fn env_disable_sound_silences_all() {
    let p = prefs();
    for req in [NotificationSound::Done, NotificationSound::Request] {
        assert_eq!(sound_str(effective_sound(req, &p, Some("claude"), Some("1"))), "none");
        assert_eq!(sound_str(effective_sound(req, &p, None, Some("1"))), "none");
    }
    assert_eq!(sound_str(effective_sound(NotificationSound::Done, &p, None, Some("0"))), "done");
    assert_eq!(sound_str(effective_sound(NotificationSound::Request, &p, None, Some("0"))), "request");
    assert_eq!(sound_str(effective_sound(NotificationSound::Done, &p, None, None)), "done");
    assert_eq!(sound_str(effective_sound(NotificationSound::Request, &p, None, None)), "request");
}

#[test]
fn sound_disabled_pref_silences() {
    let p = prefs_with(|x| x.sound_enabled = false);
    for req in [NotificationSound::Done, NotificationSound::Request, NotificationSound::None] {
        assert_eq!(sound_str(effective_sound(req, &p, Some("claude"), None)), "none");
        assert_eq!(sound_str(effective_sound(req, &p, None, None)), "none");
    }
}
