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

// ---------------------------------------------------------------------------
// Spec 06 (Phase 6C): worktree.* through a fake `WorktreeRuntime`.
//
// Filter: `cargo test -p atlasterm-core --test api_router worktree`.
// Assumed surface: `ApiRouter::with_worktrees(Arc<dyn WorktreeRuntime>)`, and in
// `api::runtime`: `WorktreeRuntime { list, create, open, remove }`,
// `WorktreeCreateRequest { repo, branch, base, location, bootstrap, agent }` and
// `WorktreeRuntimeError::{Git(WorktreeError), NotFound, InvalidParams, Conflict}`.
// Runtime results may use camelCase keys and internal `sectionId`/`paneId`; the router
// snake_cases them and expands ids into `section`/`pane` objects with `id` + `uuid`.
// ---------------------------------------------------------------------------

use atlasterm_core::api::runtime::{WorktreeCreateRequest, WorktreeRuntime, WorktreeRuntimeError};
use atlasterm_core::git::WorktreeError;
use atlasterm_core::session::PaneShellSpec;

const MAIN_REPO: &str = "C:\\work";
const UNKNOWN: &str = "C:\\nope";
const DIRTY_WT: &str = "C:\\wt\\work\\dirty";
const FEAT_X: &str = "C:\\wt\\work\\feat-x";

#[derive(Default)]
struct WtCalls {
    log: Vec<String>,
    creates: Vec<WorktreeCreateRequest>,
    removes: Vec<(String, bool)>,
    opens: Vec<(String, Option<String>)>,
}

struct FakeWorktrees {
    sessions: Arc<FakeSessions>,
    calls: Mutex<WtCalls>,
    git_missing: bool,
}

type IdPair = Arc<Mutex<(String, String)>>;

impl FakeWorktrees {
    fn first_section(&self) -> (String, String) {
        let s = self.sessions.snapshot();
        let w = &s.workspaces[0];
        (w.id.clone(), w.tabs[0].layout.panes()[0].id.clone())
    }

    /// Creates a section with one pane rooted at `root`; returns internal (section, pane).
    fn open_section(&self, name: &str, root: &str) -> (String, String) {
        let (name, root) = (name.to_string(), root.to_string());
        let ids: IdPair = Arc::new(Mutex::new((String::new(), String::new())));
        let out = ids.clone();
        self.sessions.mutate(Box::new(move |m| {
            let sec = m.create_section(&name, Some(&root));
            let sid = sec.created_id.clone().unwrap();
            let tab = m.add_tab(Some(&sid), None, PaneShellSpec::default());
            *out.lock().unwrap() = (sid, tab.secondary_id.clone().unwrap());
            MutationOutcome { changed: true, ..Default::default() }
        }));
        let v = ids.lock().unwrap().clone();
        v
    }

    fn git_check(&self) -> Result<(), WorktreeRuntimeError> {
        if self.git_missing {
            Err(WorktreeRuntimeError::Git(WorktreeError::GitNotFound))
        } else {
            Ok(())
        }
    }
}

impl WorktreeRuntime for FakeWorktrees {
    fn list(&self, repo: &str) -> Result<Value, WorktreeRuntimeError> {
        self.calls.lock().unwrap().log.push(format!("list {repo}"));
        self.git_check()?;
        if repo.eq_ignore_ascii_case(UNKNOWN) {
            return Err(WorktreeRuntimeError::NotFound(format!("not a git repository: {repo}")));
        }
        let (sid, _) = self.first_section();
        Ok(json!([
            {"path": repo, "head": "abc1234", "branch": "main", "isMain": true,
             "isBare": false, "detached": false, "locked": false, "prunable": false,
             "sectionId": sid},
            {"path": FEAT_X, "head": "def5678", "branch": "feat/x",
             "isMain": false, "isBare": false, "detached": false, "locked": false,
             "prunable": false, "sectionId": null}
        ]))
    }

    fn create(&self, request: WorktreeCreateRequest) -> Result<Value, WorktreeRuntimeError> {
        {
            let mut c = self.calls.lock().unwrap();
            c.log.push(format!("create {}", request.branch));
            c.creates.push(request.clone());
        }
        self.git_check()?;
        match request.branch.as_str() {
            "bad..name" => return Err(WorktreeRuntimeError::Git(WorktreeError::InvalidBranch)),
            "exists" => return Err(WorktreeRuntimeError::Git(WorktreeError::DestinationExists)),
            "boom" => {
                return Err(WorktreeRuntimeError::Git(WorktreeError::GitFailed {
                    args: vec!["worktree".into(), "add".into()],
                    stderr: "  fatal: boom happened\r\n".into(),
                }))
            }
            _ => {}
        }
        let slug = request.branch.replace('/', "-");
        let path = request
            .location
            .clone()
            .unwrap_or_else(|| format!("C:\\wt\\work\\{slug}"));
        let (sid, pid) = self.open_section(&request.branch, &path);
        let bootstrap = if request.bootstrap == Some(false) {
            Value::Null
        } else {
            json!({"copied": [".env"], "linked": [{"path": "node_modules", "kind": "junction"}],
                   "skipped": [], "setup": "yarn install"})
        };
        Ok(json!({"path": path, "branch": request.branch, "sectionId": sid, "paneId": pid,
                  "bootstrap": bootstrap}))
    }

    fn open(&self, path: &str, label: Option<&str>) -> Result<Value, WorktreeRuntimeError> {
        {
            let mut c = self.calls.lock().unwrap();
            c.log.push(format!("open {path}"));
            c.opens.push((path.into(), label.map(str::to_string)));
        }
        self.git_check()?;
        if path.eq_ignore_ascii_case(UNKNOWN) {
            return Err(WorktreeRuntimeError::NotFound(format!("no such path: {path}")));
        }
        let (sid, pid) = if path.eq_ignore_ascii_case(MAIN_REPO) {
            self.first_section()
        } else {
            self.open_section(label.unwrap_or("wt"), path)
        };
        Ok(json!({"path": path, "sectionId": sid, "paneId": pid}))
    }

    fn remove(&self, path: &str, force: bool) -> Result<Value, WorktreeRuntimeError> {
        {
            let mut c = self.calls.lock().unwrap();
            c.log.push(format!("remove {path}"));
            c.removes.push((path.into(), force));
        }
        self.git_check()?;
        if path.eq_ignore_ascii_case(UNKNOWN) {
            return Err(WorktreeRuntimeError::NotFound(format!("no worktree at {path}")));
        }
        if path.eq_ignore_ascii_case(MAIN_REPO) {
            return Err(WorktreeRuntimeError::Git(WorktreeError::MainWorktree));
        }
        if path.eq_ignore_ascii_case(DIRTY_WT) && !force {
            return Err(WorktreeRuntimeError::Git(WorktreeError::DirtyWorktree { dirty_count: 3 }));
        }
        Ok(json!({"path": path, "removed": true}))
    }
}

struct WtHarness {
    h: Harness,
    wt: Arc<FakeWorktrees>,
}

fn wt_harness_with(git_missing: bool) -> WtHarness {
    let sessions = Arc::new(FakeSessions(Mutex::new(SessionModel::with_noop_probe(MAIN_REPO))));
    let panes = FakePanes::new();
    let hub = Arc::new(ApiEventHub::new());
    let clock = Arc::new(VClock(Mutex::new(Duration::ZERO)));
    let wt = Arc::new(FakeWorktrees {
        sessions: sessions.clone(),
        calls: Mutex::new(WtCalls::default()),
        git_missing,
    });
    let router = ApiRouter::new(RouterDeps {
        session: sessions.clone(),
        panes: panes.clone(),
        notifier: Arc::new(NullNotifier),
        clock: clock.clone(),
        sleeper: Arc::new(VSleeper(clock)),
        resumer: Arc::new(NullResumer),
        registry: Some(Arc::new(SessionRegistry::in_memory(CommandLogLimits::default()).unwrap())),
        hub: hub.clone(),
    })
    .with_worktrees(wt.clone());
    WtHarness { h: Harness { router, panes, hub, sessions }, wt }
}

fn wt_harness() -> WtHarness {
    wt_harness_with(false)
}

fn err(h: &Harness, method: &str, params: Value) -> ApiError {
    let r = call(h, method, params);
    assert!(!r.ok, "{method} unexpectedly succeeded: {:?}", r.result);
    r.error.unwrap()
}

fn rows(v: &Value) -> Vec<Value> {
    v.as_array()
        .or_else(|| v.get("worktrees").and_then(Value::as_array))
        .unwrap_or_else(|| panic!("worktree.list result is not a list: {v}"))
        .clone()
}

/// No camelCase keys anywhere in a result (results use snake_case).
fn assert_snake_case(v: &Value) {
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                assert!(!k.chars().any(|c| c.is_ascii_uppercase()), "camelCase key {k:?} in {v}");
                assert_snake_case(child);
            }
        }
        Value::Array(items) => items.iter().for_each(assert_snake_case),
        _ => {}
    }
}

// --- happy paths -----------------------------------------------------------

#[test]
fn worktree_list_happy_path_snake_case_with_section() {
    let t = wt_harness();
    let v = ok(&t.h, "worktree.list", json!({"repo": MAIN_REPO}));
    assert_snake_case(&v);
    let rows = rows(&v);
    assert_eq!(rows.len(), 2, "{v}");
    assert_eq!(rows[0]["path"], MAIN_REPO);
    assert_eq!(rows[0]["branch"], "main");
    assert_eq!(rows[0]["is_main"], true);
    assert_eq!(rows[1]["branch"], "feat/x");
    assert_eq!(rows[1]["is_main"], false);
    // The matched section is exposed with its public id.
    assert!(rows[0].to_string().contains("\"w1\""), "row 0 lacks section w1: {}", rows[0]);
    assert_eq!(t.wt.calls.lock().unwrap().log, vec![format!("list {MAIN_REPO}")]);
}

#[test]
fn worktree_list_without_repo_still_calls_runtime() {
    let t = wt_harness();
    let r = call(&t.h, "worktree.list", json!({}));
    assert!(r.ok, "worktree.list without repo failed: {:?}", r.error);
    let log = t.wt.calls.lock().unwrap().log.clone();
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(log[0].starts_with("list "), "{log:?}");
}

#[test]
fn worktree_create_happy_path_returns_section_and_pane() {
    let t = wt_harness();
    let v = ok(
        &t.h,
        "worktree.create",
        json!({"repo": MAIN_REPO, "branch": "feat/x", "base": "main", "agent": "claude"}),
    );
    assert_snake_case(&v);
    assert_eq!(v["path"], FEAT_X);
    assert_eq!(v["branch"], "feat/x");

    let snap = t.h.sessions.snapshot();
    assert_eq!(snap.workspaces.len(), 2);
    let new_sec = &snap.workspaces[1];
    let new_pane = new_sec.tabs[0].layout.panes()[0].id.clone();

    assert_eq!(v["section"]["id"], "w2", "{v}");
    assert_eq!(v["section"]["uuid"], json!(new_sec.id), "{v}");
    assert_eq!(v["pane"]["id"], "w2:p1", "{v}");
    assert_eq!(v["pane"]["uuid"], json!(new_pane), "{v}");

    let b = &v["bootstrap"];
    assert!(b.is_object(), "bootstrap report expected: {v}");
    assert_eq!(b["copied"], json!([".env"]));
    assert_eq!(b["setup"], "yarn install");

    let calls = t.wt.calls.lock().unwrap();
    let req = &calls.creates[0];
    assert_eq!(req.repo, MAIN_REPO);
    assert_eq!(req.branch, "feat/x");
    assert_eq!(req.base.as_deref(), Some("main"));
    assert_eq!(req.agent.as_deref(), Some("claude"));
    assert_eq!(req.location, None);
    assert_eq!(req.bootstrap, None, "absent bootstrap param must stay None (runtime default)");
}

#[test]
fn worktree_create_passes_location_and_no_bootstrap() {
    let t = wt_harness();
    let v = ok(
        &t.h,
        "worktree.create",
        json!({"repo": MAIN_REPO, "branch": "feat/y", "location": "D:\\trees\\y", "bootstrap": false}),
    );
    assert_eq!(v["path"], "D:\\trees\\y");
    assert!(v.get("bootstrap").is_some(), "create result must carry bootstrap: {v}");
    assert!(v["bootstrap"].is_null(), "{v}");
    let calls = t.wt.calls.lock().unwrap();
    assert_eq!(calls.creates[0].location.as_deref(), Some("D:\\trees\\y"));
    assert_eq!(calls.creates[0].bootstrap, Some(false));
}

#[test]
fn worktree_open_happy_path_new_and_existing() {
    let t = wt_harness();
    // A new path opens a new section.
    let v = ok(&t.h, "worktree.open", json!({"path": "C:\\wt\\work\\feat-z", "label": "Z"}));
    assert_snake_case(&v);
    assert_eq!(v["path"], "C:\\wt\\work\\feat-z");
    assert_eq!(v["section"]["id"], "w2", "{v}");
    assert!(v["section"]["uuid"].as_str().is_some_and(|u| u.len() >= 32), "{v}");
    assert_eq!(v["pane"]["id"], "w2:p1", "{v}");

    // A path that already has a section returns that section.
    let v = ok(&t.h, "worktree.open", json!({"path": MAIN_REPO}));
    assert_eq!(v["section"]["id"], "w1", "{v}");
    assert_eq!(t.h.sessions.snapshot().workspaces.len(), 2);

    let calls = t.wt.calls.lock().unwrap();
    assert_eq!(calls.opens[0], ("C:\\wt\\work\\feat-z".to_string(), Some("Z".to_string())));
    assert_eq!(calls.opens[1], (MAIN_REPO.to_string(), None));
}

#[test]
fn worktree_remove_happy_path_and_force_passthrough() {
    let t = wt_harness();
    let v = ok(&t.h, "worktree.remove", json!({"path": FEAT_X}));
    assert_snake_case(&v);
    assert_eq!(v["path"], FEAT_X);

    // A dirty worktree is removable only with force.
    ok(&t.h, "worktree.remove", json!({"path": DIRTY_WT, "force": true}));
    let calls = t.wt.calls.lock().unwrap();
    assert_eq!(calls.removes[0], (FEAT_X.to_string(), false), "force defaults to false");
    assert_eq!(calls.removes[1], (DIRTY_WT.to_string(), true));
}

// --- error mapping ---------------------------------------------------------

#[test]
fn worktree_error_dirty_maps_to_conflict() {
    let t = wt_harness();
    let e = err(&t.h, "worktree.remove", json!({"path": DIRTY_WT}));
    assert_eq!(e.code, ApiErrorCode::Conflict);
    assert!(e.message.contains("3 uncommitted changes"), "{}", e.message);
    assert!(e.message.contains("pass force"), "{}", e.message);
}

#[test]
fn worktree_error_main_worktree_and_destination_exists_map_to_conflict() {
    let t = wt_harness();
    assert_eq!(err(&t.h, "worktree.remove", json!({"path": MAIN_REPO})).code, ApiErrorCode::Conflict);
    assert_eq!(
        err(&t.h, "worktree.create", json!({"repo": MAIN_REPO, "branch": "exists"})).code,
        ApiErrorCode::Conflict
    );
}

#[test]
fn worktree_error_git_failed_maps_to_conflict_with_trimmed_stderr() {
    let t = wt_harness();
    let e = err(&t.h, "worktree.create", json!({"repo": MAIN_REPO, "branch": "boom"}));
    assert_eq!(e.code, ApiErrorCode::Conflict);
    assert!(e.message.contains("fatal: boom happened"), "{}", e.message);
    assert!(!e.message.ends_with(['\r', '\n', ' ']), "stderr not trimmed: {:?}", e.message);
}

#[test]
fn worktree_error_missing_branch_is_invalid_params() {
    let t = wt_harness();
    let e = err(&t.h, "worktree.create", json!({"repo": MAIN_REPO}));
    assert_eq!(e.code, ApiErrorCode::InvalidParams);
    assert!(e.message.contains("branch"), "{}", e.message);
    assert!(t.wt.calls.lock().unwrap().creates.is_empty(), "runtime must not be called");
}

#[test]
fn worktree_error_missing_required_params_are_invalid_params() {
    let t = wt_harness();
    assert_eq!(
        err(&t.h, "worktree.create", json!({"branch": "feat/x"})).code,
        ApiErrorCode::InvalidParams,
        "missing repo"
    );
    assert_eq!(err(&t.h, "worktree.open", json!({})).code, ApiErrorCode::InvalidParams);
    assert_eq!(err(&t.h, "worktree.remove", json!({})).code, ApiErrorCode::InvalidParams);
    let calls = t.wt.calls.lock().unwrap();
    assert!(calls.creates.is_empty() && calls.opens.is_empty() && calls.removes.is_empty());
}

#[test]
fn worktree_error_invalid_branch_is_invalid_params() {
    let t = wt_harness();
    let e = err(&t.h, "worktree.create", json!({"repo": MAIN_REPO, "branch": "bad..name"}));
    assert_eq!(e.code, ApiErrorCode::InvalidParams);
}

#[test]
fn worktree_error_unknown_path_is_not_found() {
    let t = wt_harness();
    assert_eq!(err(&t.h, "worktree.remove", json!({"path": UNKNOWN})).code, ApiErrorCode::NotFound);
    assert_eq!(err(&t.h, "worktree.open", json!({"path": UNKNOWN})).code, ApiErrorCode::NotFound);
    assert_eq!(err(&t.h, "worktree.list", json!({"repo": UNKNOWN})).code, ApiErrorCode::NotFound);
}

#[test]
fn worktree_error_git_missing_is_unsupported() {
    let t = wt_harness_with(true);
    assert_eq!(err(&t.h, "worktree.list", json!({"repo": MAIN_REPO})).code, ApiErrorCode::Unsupported);
    assert_eq!(
        err(&t.h, "worktree.create", json!({"repo": MAIN_REPO, "branch": "feat/x"})).code,
        ApiErrorCode::Unsupported
    );
    assert_eq!(err(&t.h, "worktree.remove", json!({"path": FEAT_X})).code, ApiErrorCode::Unsupported);
}

#[test]
fn worktree_failed_create_leaves_session_unchanged() {
    let t = wt_harness();
    let before = t.h.sessions.snapshot().workspaces.len();
    err(&t.h, "worktree.create", json!({"repo": MAIN_REPO, "branch": "exists"}));
    assert_eq!(t.h.sessions.snapshot().workspaces.len(), before);
}

// --- no runtime / schema ---------------------------------------------------

#[test]
fn worktree_without_runtime_is_unsupported() {
    let h = harness();
    for (m, p) in [
        ("worktree.list", json!({})),
        ("worktree.create", json!({"repo": MAIN_REPO, "branch": "feat/x"})),
        ("worktree.open", json!({"path": MAIN_REPO})),
        ("worktree.remove", json!({"path": MAIN_REPO})),
    ] {
        assert_eq!(err_code(&h, m, p), ApiErrorCode::Unsupported, "{m}");
    }
}

#[test]
fn worktree_methods_listed_in_server_schema() {
    for h in [harness(), wt_harness().h] {
        let text = ok(&h, "server.schema", json!({})).to_string();
        for m in ["worktree.list", "worktree.create", "worktree.open", "worktree.remove"] {
            assert!(text.contains(m), "schema missing {m}");
        }
    }
}
