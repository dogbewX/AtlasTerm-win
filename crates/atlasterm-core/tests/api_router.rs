//! ApiRouter acceptance tests (spec 02, criteria 1 and 2).
//!
//! Filters: `api_router` (everything here), `agent_wait_pid_pinned`, `agent_prompt_blocked`.
//!
//! The router is driven entirely through in-memory fakes of the traits in
//! `atlasterm_core::api::runtime` and `SessionRegistry::in_memory`.
//! Assumed construction surface (adapt the fakes block below if the builder differs):
//!   `ApiRouter::new(RouterDeps { sessions, panes, notifier, clock, sleeper, resumer, registry, hub })`
//!   `router.handle(ApiRequest, ConnId) -> ApiOutcome::{Response(ApiResponse), Subscribed{..}}`

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use atlasterm_core::agents::{
    AgentExplanation, AgentObservation, AgentState, ProcessInfoRecord, StopResult, StopSignal,
    StopTargets,
};
use atlasterm_core::api::router::{ApiOutcome, ApiRouter};
use atlasterm_core::api::runtime::{
    Notifier, PaneRuntime, ReadSource, RouterDeps, SessionAccess, SessionResumer, Sleeper,
};
use atlasterm_core::api::{
    ApiError, ApiErrorCode, ApiEventHub, ApiRequest, ApiResponse, Clock, RequestId,
};
use atlasterm_core::registry::{CommandLogLimits, SessionRegistry};
use atlasterm_core::session::{MutationOutcome, Session, SessionModel};

// ---------------------------------------------------------------------------
// Fakes
// ---------------------------------------------------------------------------

struct FakeSessions(Mutex<SessionModel>);

impl SessionAccess for FakeSessions {
    fn snapshot(&self) -> Session {
        self.0.lock().unwrap().snapshot()
    }
    fn mutate(&self, f: Box<dyn FnOnce(&mut SessionModel) -> MutationOutcome + '_>) -> Session {
        let mut m = self.0.lock().unwrap();
        f(&mut m);
        m.snapshot()
    }
}

#[derive(Default)]
struct PaneState {
    sent: Vec<(String, String)>,
    screen: Vec<String>,
    live: bool,
    occupant: Vec<Option<u32>>, // popped front per call; last value sticks
    signals: Vec<StopSignal>,
}

struct FakePanes(Mutex<PaneState>);

impl FakePanes {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(PaneState {
            live: true,
            screen: vec!["PS C:\\> ready".into()],
            occupant: vec![Some(100)],
            ..Default::default()
        })))
    }
    fn sent(&self) -> Vec<(String, String)> {
        self.0.lock().unwrap().sent.clone()
    }
}

impl PaneRuntime for FakePanes {
    fn send_text(&self, pane: &str, text: &str) -> Result<(), String> {
        self.0.lock().unwrap().sent.push((pane.into(), text.into()));
        Ok(())
    }
    fn read_lines(&self, _pane: &str, _mode: ReadSource, _count: usize) -> Result<Vec<String>, String> {
        Ok(self.0.lock().unwrap().screen.clone())
    }
    fn shell_pid(&self, _pane: &str) -> Option<u32> {
        Some(50)
    }
    fn occupant_pid(&self, _pane: &str) -> Option<u32> {
        let mut s = self.0.lock().unwrap();
        if s.occupant.len() > 1 {
            s.occupant.remove(0)
        } else {
            s.occupant[0]
        }
    }
    fn process_info(&self, _pane: &str) -> Option<ProcessInfoRecord> {
        None
    }
    fn explain(&self, _pane: &str) -> Option<AgentExplanation> {
        None
    }
    fn stop_targets(&self, _pane: &str) -> Option<StopTargets> {
        None
    }
    fn signal(&self, _pane: &str, sig: StopSignal) -> Result<StopResult, String> {
        self.0.lock().unwrap().signals.push(sig);
        Ok(StopResult {
            signal: sig,
            leader_name: String::new(),
            total_targets: 0,
            signalled: 0,
            failed: vec![],
            target_pids: vec![],
            running_pids: vec![],
        })
    }
    fn has_live_pty(&self, _pane: &str) -> bool {
        self.0.lock().unwrap().live
    }
    fn wait_for_output_change(&self, _pane: &str, _timeout: Duration) -> bool {
        false
    }
}

struct NullNotifier;
impl Notifier for NullNotifier {
    fn show(&self, _title: &str, _body: &str, _sound: &str, _pane: Option<&str>, _source: &str) {}
}

struct NullResumer;
impl SessionResumer for NullResumer {
    fn resume(&self, _session_id: &str, _params: &Value) -> Result<Value, ApiError> {
        Ok(json!({}))
    }
}

/// Virtual clock: sleeping advances time and never blocks.
struct VClock(Mutex<Duration>);
impl Clock for VClock {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap()
    }
}
struct VSleeper(Arc<VClock>);
impl Sleeper for VSleeper {
    fn sleep(&self, d: Duration) {
        *self.0 .0.lock().unwrap() += d;
    }
}

struct Harness {
    router: ApiRouter,
    panes: Arc<FakePanes>,
    hub: Arc<ApiEventHub>,
    sessions: Arc<FakeSessions>,
}

fn harness_with(with_registry: bool) -> Harness {
    let sessions = Arc::new(FakeSessions(Mutex::new(SessionModel::with_noop_probe("C:\\work"))));
    let panes = FakePanes::new();
    let hub = Arc::new(ApiEventHub::new());
    let clock = Arc::new(VClock(Mutex::new(Duration::ZERO)));
    let registry = with_registry
        .then(|| Arc::new(SessionRegistry::in_memory(CommandLogLimits::default()).unwrap()));
    let router = ApiRouter::new(RouterDeps {
        session: sessions.clone(),
        panes: panes.clone(),
        notifier: Arc::new(NullNotifier),
        clock: clock.clone(),
        sleeper: Arc::new(VSleeper(clock)),
        resumer: Arc::new(NullResumer),
        registry,
        hub: hub.clone(),
    });
    Harness { router, panes, hub, sessions }
}

fn harness() -> Harness {
    harness_with(true)
}

fn call(h: &Harness, method: &str, params: Value) -> ApiResponse {
    let req = ApiRequest { id: RequestId::Int(1), method: method.into(), params };
    match h.router.handle(req, 1) {
        ApiOutcome::Response(r) => r,
        other => panic!("expected response for {method}, got {other:?}"),
    }
}

fn ok(h: &Harness, method: &str, params: Value) -> Value {
    let r = call(h, method, params);
    assert!(r.ok, "{method} failed: {:?}", r.error);
    r.result.unwrap()
}

fn err_code(h: &Harness, method: &str, params: Value) -> ApiErrorCode {
    let r = call(h, method, params);
    assert!(!r.ok, "{method} unexpectedly succeeded");
    r.error.unwrap().code
}

/// Puts an agent on the fresh session's first pane (public id `w1:p1`).
fn set_agent(h: &Harness, state: AgentState, pid: u32) {
    let pane_id = h.sessions.snapshot().workspaces[0].tabs[0]
        .layout
        .panes()[0]
        .id
        .clone();
    h.sessions.mutate(Box::new(move |m| {
        m.set_pane_agent(
            &pane_id,
            Some(&AgentObservation {
                kind_id: "claude".into(),
                display_name: "Claude".into(),
                pid,
                command_line: "claude".into(),
                state,
                reason: "test".into(),
                since_epoch_ms: 1,
            }),
        );
        MutationOutcome { changed: true, ..Default::default() }
    }));
}

// ---------------------------------------------------------------------------
// Happy paths
// ---------------------------------------------------------------------------

#[test]
fn api_router_server_ping_version_schema() {
    let h = harness();
    assert_eq!(ok(&h, "server.ping", json!({})), json!({}));
    let v = ok(&h, "server.version", json!({}));
    assert_eq!(v["version"], atlasterm_core::VERSION);
    assert_eq!(v["protocol"], 1);
    let schema = ok(&h, "server.schema", json!({}));
    let text = schema.to_string();
    for m in ["server.ping", "pane.split", "agent.wait", "history.list", "commands.saved.save"] {
        assert!(text.contains(m), "schema missing {m}");
    }
}

#[test]
fn api_router_session_snapshot_has_public_and_internal_ids() {
    let h = harness();
    let snap = ok(&h, "session.snapshot", json!({}));
    assert!(snap.to_string().contains("\"w1\""));
    let sec = ok(&h, "section.get", json!({"section": "w1"}));
    assert_eq!(sec["id"], "w1");
    assert!(sec["uuid"].as_str().is_some_and(|u| u.len() >= 32));
    // Internal UUID is accepted as an alias.
    let again = ok(&h, "section.get", json!({"section": sec["uuid"]}));
    assert_eq!(again["id"], "w1");
}

#[test]
fn api_router_section_tab_pane_creation() {
    let h = harness();
    let s = ok(&h, "section.create", json!({"name": "Docs"}));
    assert_eq!(s["id"], "w2");
    let t = ok(&h, "tab.create", json!({"workspace": "w2"}));
    assert_eq!(t["id"], "w2:t1");
    let p = ok(&h, "pane.split", json!({"pane": "w1:p1"}));
    assert_eq!(p["id"], "w1:p2");
    let list = ok(&h, "pane.list", json!({}));
    assert!(list.to_string().contains("w1:p2"));
}

#[test]
fn api_router_mutations_publish_diff_events() {
    let h = harness();
    h.hub.subscribe(7, vec!["pane.*".into()]);
    ok(&h, "pane.split", json!({"pane": "w1:p1"}));
    let names: Vec<String> = h.hub.drain(7).into_iter().map(|e| e.event).collect();
    assert!(names.iter().any(|n| n == "pane.created"), "got {names:?}");
}

#[test]
fn api_router_send_text_and_read() {
    let h = harness();
    ok(&h, "pane.send_text", json!({"pane": "w1:p1", "text": "echo hi"}));
    ok(&h, "pane.run", json!({"pane": "w1:p1", "text": "dir"}));
    let sent = h.panes.sent();
    assert_eq!(sent[0].1, "echo hi");
    assert_eq!(sent[1].1, "dir\r");
    ok(&h, "pane.send_keys", json!({"pane": "w1:p1", "keys": ["ctrl+c"]}));
    assert_eq!(h.panes.sent().last().unwrap().1, "\u{3}");
    let r = ok(&h, "pane.read", json!({"pane": "w1:p1", "mode": "visible"}));
    assert!(r.to_string().contains("ready"));
}

#[test]
fn api_router_history_and_saved_commands() {
    let h = harness();
    let list = ok(&h, "history.list", json!({}));
    assert!(list.is_array() || list.get("sessions").is_some());
    let saved = ok(&h, "commands.saved.save", json!({"name": "build", "command": "cargo build"}));
    assert!(saved.to_string().contains("cargo build"));
    let all = ok(&h, "commands.saved.list", json!({}));
    assert!(all.to_string().contains("cargo build"));
}

#[test]
fn api_router_pane_has_no_pty_times_out_with_not_found() {
    let h = harness();
    h.panes.0.lock().unwrap().live = false;
    let r = call(&h, "pane.run", json!({"pane": "w1:p1", "text": "x"}));
    let e = r.error.unwrap();
    assert_eq!(e.code, ApiErrorCode::NotFound);
    assert!(e.message.contains("pane has no running terminal"));
    assert!(h.panes.sent().is_empty());
}

// ---------------------------------------------------------------------------
// One test per error code
// ---------------------------------------------------------------------------

#[test]
fn api_router_error_not_found() {
    let h = harness();
    assert_eq!(err_code(&h, "pane.get", json!({"pane": "w9:p9"})), ApiErrorCode::NotFound);
    assert_eq!(err_code(&h, "section.get", json!({"section": "w42"})), ApiErrorCode::NotFound);
}

#[test]
fn api_router_error_invalid_params() {
    let h = harness();
    assert_eq!(err_code(&h, "pane.send_text", json!({"pane": "w1:p1"})), ApiErrorCode::InvalidParams);
    assert_eq!(err_code(&h, "pane.get", json!({"pane": "not-an-id!"})), ApiErrorCode::InvalidParams);
    assert_eq!(
        err_code(&h, "pane.send_keys", json!({"pane": "w1:p1", "keys": ["hyper+q"]})),
        ApiErrorCode::InvalidParams
    );
}

#[test]
fn api_router_error_unsupported() {
    let h = harness();
    let r = call(&h, "worktree.list", json!({}));
    let e = r.error.unwrap();
    assert_eq!(e.code, ApiErrorCode::Unsupported);
    assert!(e.message.contains("worktrees arrive with spec 06"));
    assert_eq!(err_code(&h, "bogus.method", json!({})), ApiErrorCode::Unsupported);

    let no_reg = harness_with(false);
    for m in ["history.list", "session.commands", "commands.search", "commands.saved.list"] {
        assert_eq!(err_code(&no_reg, m, json!({})), ApiErrorCode::Unsupported, "{m}");
    }
}

#[test]
fn api_router_error_conflict() {
    let h = harness();
    // Removing the only section is refused.
    assert_eq!(err_code(&h, "section.remove", json!({"section": "w1"})), ApiErrorCode::Conflict);
    // Renaming onto an existing name is refused.
    ok(&h, "section.create", json!({"name": "Docs"}));
    assert_eq!(
        err_code(&h, "section.rename", json!({"section": "w1", "name": "Docs"})),
        ApiErrorCode::Conflict
    );
}

#[test]
fn api_router_error_agent_blocked() {
    let h = harness();
    set_agent(&h, AgentState::Blocked, 100);
    assert_eq!(
        err_code(&h, "agent.prompt", json!({"agent": "w1:p1", "text": "go"})),
        ApiErrorCode::AgentBlocked
    );
}

#[test]
fn api_router_error_timeout() {
    let h = harness();
    let code = err_code(
        &h,
        "pane.wait_for_output",
        json!({"pane": "w1:p1", "pattern": "NEVER", "timeout_ms": 200}),
    );
    assert_eq!(code, ApiErrorCode::Timeout);
}

// ---------------------------------------------------------------------------
// Criterion 2
// ---------------------------------------------------------------------------

#[test]
fn agent_wait_pid_pinned_pid_changes() {
    let h = harness();
    set_agent(&h, AgentState::Working, 100);
    // Occupant is 100 when the call starts, then a different process takes over.
    h.panes.0.lock().unwrap().occupant = vec![Some(100), Some(200)];
    let code = err_code(
        &h,
        "agent.wait",
        json!({"agent": "w1:p1", "state": "done", "timeout_ms": 60000}),
    );
    assert_eq!(code, ApiErrorCode::NotFound);
}

#[test]
fn agent_wait_pid_pinned_process_disappears() {
    let h = harness();
    set_agent(&h, AgentState::Working, 100);
    h.panes.0.lock().unwrap().occupant = vec![Some(100), None];
    let code = err_code(
        &h,
        "agent.wait",
        json!({"agent": "w1:p1", "state": "done", "timeout_ms": 60000}),
    );
    assert_eq!(code, ApiErrorCode::NotFound);
}

#[test]
fn agent_wait_pid_pinned_returns_when_state_reached() {
    let h = harness();
    set_agent(&h, AgentState::Done, 100);
    let r = call(&h, "agent.wait", json!({"agent": "w1:p1", "state": "done", "timeout_ms": 1000}));
    assert!(r.ok, "{:?}", r.error);
}

#[test]
fn agent_prompt_blocked_sends_nothing() {
    let h = harness();
    set_agent(&h, AgentState::Blocked, 100);
    let r = call(&h, "agent.prompt", json!({"agent": "w1:p1", "text": "continue"}));
    assert_eq!(r.error.unwrap().code, ApiErrorCode::AgentBlocked);
    assert!(h.panes.sent().is_empty(), "no text may be sent to a blocked agent");
}

#[test]
fn agent_prompt_blocked_not_triggered_when_working() {
    let h = harness();
    set_agent(&h, AgentState::Working, 100);
    let r = call(&h, "agent.prompt", json!({"agent": "w1:p1", "text": "continue"}));
    assert!(r.ok, "{:?}", r.error);
    assert!(h.panes.sent().iter().any(|(_, t)| t.starts_with("continue")));
}
