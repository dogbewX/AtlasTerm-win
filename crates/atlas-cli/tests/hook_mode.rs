//! Process-level tests for `atlas pane report-agent-session ... --stdin-json` (hook mode).
//!
//! Hook mode runs inside agent CLIs on every session start, so it must never print anything and
//! never exit non-zero. When a pipe server is listening it sends exactly one
//! `pane.report_agent_session` request.

#![cfg(windows)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use atlasterm_core::api::{
    ApiError, ApiErrorCode, ApiEventHub, ApiOutcome, ApiRequest, ApiResponse, ConnId,
};
use atlasterm_win::pipe_server::{PipeServer, PipeServerHandle, RequestHandler};
use serde_json::{json, Value};

static COUNTER: AtomicU32 = AtomicU32::new(0);

const CLAUDE_ID: &str = "0f9c1e2a-5b6d-4c3e-9a8b-7d6e5f4a3b2c";

fn tag() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    format!("{}-{nanos}-{n}", std::process::id())
}

fn absent_pipe() -> String {
    format!(r"\\.\pipe\atlasterm-test-{}", tag())
}

/// A private `LOCALAPPDATA` so a stray offline fallback can never touch the real data dir.
fn temp_root() -> PathBuf {
    let root = std::env::temp_dir().join(format!("atlas-hook-mode-{}", tag()));
    std::fs::create_dir_all(&root).expect("create temp root");
    root
}

fn hook_args(kind: &str) -> Vec<String> {
    vec![
        "pane".into(),
        "report-agent-session".into(),
        "--agent".into(),
        kind.into(),
        "--stdin-json".into(),
        "--hook-marker".into(),
        format!("atlasterm-integration:{kind}:v1"),
    ]
}

struct Run {
    pane: Option<String>,
    pipe: String,
    args: Vec<String>,
    stdin: Vec<u8>,
    envs: Vec<(String, String)>,
}

impl Run {
    fn new(args: Vec<String>, pipe: &str) -> Self {
        Self {
            pane: None,
            pipe: pipe.to_string(),
            args,
            stdin: Vec::new(),
            envs: Vec::new(),
        }
    }

    fn pane(mut self, pane: &str) -> Self {
        self.pane = Some(pane.to_string());
        self
    }

    fn stdin(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.stdin = bytes.into();
        self
    }

    fn env(mut self, key: &str, value: &str) -> Self {
        self.envs.push((key.to_string(), value.to_string()));
        self
    }

    fn command(&self, root: &Path) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_atlas"));
        cmd.args(&self.args)
            .env("LOCALAPPDATA", root)
            .env("ATLASTERM_SOCKET", &self.pipe)
            .env_remove("ANTIGRAVITY_CONVERSATION_ID");
        match &self.pane {
            Some(p) => {
                cmd.env("ATLASTERM_PANE", p);
            }
            None => {
                cmd.env_remove("ATLASTERM_PANE");
            }
        }
        for (k, v) in &self.envs {
            cmd.env(k, v);
        }
        cmd
    }

    fn output(self) -> Output {
        let root = temp_root();
        let mut child = self
            .command(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn atlas");
        let mut stdin = child.stdin.take().expect("stdin pipe");
        let payload = self.stdin.clone();
        // Write on a thread: hook mode reads at most 64 KB, so a large payload may block.
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&payload);
            drop(stdin);
        });
        let out = wait_with_deadline(child, Duration::from_secs(20));
        let _ = writer.join();
        let _ = std::fs::remove_dir_all(&root);
        out
    }
}

fn wait_with_deadline(mut child: Child, limit: Duration) -> Output {
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait().expect("try_wait") {
            Some(_) => return child.wait_with_output().expect("collect output"),
            None if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("atlas hook mode did not exit within {limit:?}");
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn assert_silent_success(out: &Output, what: &str) {
    assert_eq!(
        out.status.code(),
        Some(0),
        "{what}: hook mode must exit 0; stdout={:?} stderr={:?}",
        stdout(out),
        stderr(out)
    );
    assert!(
        out.stdout.is_empty(),
        "{what}: stdout must be empty, got {:?}",
        stdout(out)
    );
    assert!(
        out.stderr.is_empty(),
        "{what}: stderr must be empty, got {:?}",
        stderr(out)
    );
}

fn claude_payload(id: &str) -> String {
    json!({
        "session_id": id,
        "transcript_path": r"C:\Users\dev\.claude\projects\x\session.jsonl",
        "cwd": r"C:\demo",
        "hook_event_name": "SessionStart",
        "source": "startup"
    })
    .to_string()
}

/// A pipe server that records every request and answers with `respond`.
struct Recorder {
    pipe: String,
    server: Option<PipeServerHandle>,
    rx: mpsc::Receiver<ApiRequest>,
}

impl Recorder {
    fn start(ok: bool) -> Self {
        let pipe = format!(r"\\.\pipe\atlasterm-hook-test-{}", tag());
        let (tx, rx) = mpsc::channel::<ApiRequest>();
        let tx = Mutex::new(tx);
        let handler: RequestHandler = Arc::new(move |req: ApiRequest, _conn: ConnId| {
            let _ = tx.lock().unwrap().send(req.clone());
            if ok {
                ApiOutcome::Response(ApiResponse::success(
                    req.id,
                    json!({ "pane": "w1:p1", "agent": "claude", "session": "x" }),
                ))
            } else {
                ApiOutcome::Response(ApiResponse::failure(
                    Some(req.id),
                    ApiError::new(ApiErrorCode::NotFound, "pane not found: w1:p1"),
                ))
            }
        });
        let hub = Arc::new(ApiEventHub::new());
        let server = PipeServer::start(&pipe, handler, hub).expect("start pipe server");
        Self {
            pipe,
            server: Some(server),
            rx,
        }
    }

    fn requests(&self) -> Vec<ApiRequest> {
        let mut all = Vec::new();
        while let Ok(req) = self.rx.recv_timeout(Duration::from_millis(200)) {
            all.push(req);
        }
        all
    }

    fn only_request(&self) -> ApiRequest {
        let reqs = self.requests();
        assert_eq!(
            reqs.len(),
            1,
            "hook mode must send exactly one request, got {:?}",
            reqs.iter().map(|r| r.method.clone()).collect::<Vec<_>>()
        );
        reqs.into_iter().next().unwrap()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            server.shutdown();
        }
    }
}

fn resume_of(params: &Value) -> Option<Vec<String>> {
    params
        .get("resume_command")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|v| {
                    v.as_str()
                        .expect("resume_command items are strings")
                        .to_string()
                })
                .collect()
        })
}

// ---------------------------------------------------------------------------
// Acceptance criterion 1
// ---------------------------------------------------------------------------

#[test]
fn hook_without_atlasterm_pane_is_silent_and_exits_zero() {
    let out = Run::new(hook_args("claude"), &absent_pipe())
        .stdin(claude_payload(CLAUDE_ID))
        .output();
    assert_silent_success(&out, "ATLASTERM_PANE unset");
}

#[test]
fn hook_with_empty_atlasterm_pane_is_silent_and_exits_zero() {
    let out = Run::new(hook_args("claude"), &absent_pipe())
        .pane("")
        .stdin(claude_payload(CLAUDE_ID))
        .output();
    assert_silent_success(&out, "ATLASTERM_PANE empty");
}

#[test]
fn hook_with_pane_but_no_server_is_silent_and_exits_zero() {
    let out = Run::new(hook_args("claude"), &absent_pipe())
        .pane("w1:p1")
        .stdin(claude_payload(CLAUDE_ID))
        .output();
    assert_silent_success(&out, "no pipe server");
}

#[test]
fn hook_with_invalid_session_id_is_silent_and_exits_zero() {
    for bad in ["bad id with spaces", "../../etc", "a;b", "$(whoami)", ""] {
        let out = Run::new(hook_args("claude"), &absent_pipe())
            .pane("w1:p1")
            .stdin(claude_payload(bad))
            .output();
        assert_silent_success(&out, &format!("invalid id {bad:?}"));
    }
}

#[test]
fn hook_with_too_long_session_id_is_silent_and_exits_zero() {
    let long = "a".repeat(129);
    let out = Run::new(hook_args("claude"), &absent_pipe())
        .pane("w1:p1")
        .stdin(claude_payload(&long))
        .output();
    assert_silent_success(&out, "129-char id");
}

// ---------------------------------------------------------------------------
// Silent failure modes
// ---------------------------------------------------------------------------

#[test]
fn hook_with_non_json_stdin_is_silent() {
    for payload in [
        "not json at all",
        "{\"session_id\":",
        "[1,2,3]",
        "\"str\"",
        "",
    ] {
        let out = Run::new(hook_args("claude"), &absent_pipe())
            .pane("w1:p1")
            .stdin(payload)
            .output();
        assert_silent_success(&out, &format!("payload {payload:?}"));
    }
}

#[test]
fn hook_with_missing_agent_is_silent() {
    let args: Vec<String> = ["pane", "report-agent-session", "--stdin-json"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let out = Run::new(args, &absent_pipe())
        .pane("w1:p1")
        .stdin(claude_payload(CLAUDE_ID))
        .output();
    assert_silent_success(&out, "missing --agent");
}

#[test]
fn hook_with_agent_flag_missing_its_value_is_silent() {
    let args: Vec<String> = ["pane", "report-agent-session", "--stdin-json", "--agent"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let out = Run::new(args, &absent_pipe())
        .pane("w1:p1")
        .stdin(claude_payload(CLAUDE_ID))
        .output();
    assert_silent_success(&out, "--agent without value");
}

#[test]
fn hook_with_unknown_extra_flags_is_silent() {
    let mut args = hook_args("claude");
    args.extend([
        "--frobnicate".to_string(),
        "--weird=1".to_string(),
        "loose".to_string(),
    ]);
    let out = Run::new(args, &absent_pipe())
        .pane("w1:p1")
        .stdin(claude_payload(CLAUDE_ID))
        .output();
    assert_silent_success(&out, "unknown flags");
}

#[test]
fn hook_with_oversized_stdin_is_silent() {
    // A payload far larger than the 64 KB cap: truncated JSON just means no report.
    let filler = "x".repeat(300 * 1024);
    let payload = json!({ "padding": filler, "session_id": CLAUDE_ID }).to_string();
    let out = Run::new(hook_args("claude"), &absent_pipe())
        .pane("w1:p1")
        .stdin(payload)
        .output();
    assert_silent_success(&out, "oversized stdin");
}

#[test]
fn hook_with_server_error_response_is_silent() {
    let server = Recorder::start(false);
    let out = Run::new(hook_args("claude"), &server.pipe)
        .pane("w1:p1")
        .stdin(claude_payload(CLAUDE_ID))
        .output();
    assert_silent_success(&out, "server returns an API error");
    let req = server.only_request();
    assert_eq!(req.method, "pane.report_agent_session");
}

#[test]
fn hook_does_not_wait_forever_when_stdin_stays_open() {
    // The agent may never close stdin; hook mode caps the read at ~2 s.
    let root = temp_root();
    let child = Run::new(hook_args("claude"), &absent_pipe())
        .pane("w1:p1")
        .command(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn atlas");
    // Keep stdin open by holding the pipe handle inside the child struct.
    let started = Instant::now();
    let out = wait_with_deadline(child, Duration::from_secs(15));
    let _ = std::fs::remove_dir_all(&root);
    assert_silent_success(&out, "stdin left open");
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "hook mode must give up reading stdin after about 2 s"
    );
}

#[test]
fn hook_without_pane_exits_without_reading_open_stdin() {
    let root = temp_root();
    let child = Run::new(hook_args("claude"), &absent_pipe())
        .command(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn atlas");
    let out = wait_with_deadline(child, Duration::from_secs(15));
    let _ = std::fs::remove_dir_all(&root);
    assert_silent_success(&out, "no pane, stdin open");
}

// ---------------------------------------------------------------------------
// The report request
// ---------------------------------------------------------------------------

#[test]
fn hook_sends_one_report_request_for_claude() {
    let server = Recorder::start(true);
    let out = Run::new(hook_args("claude"), &server.pipe)
        .pane("w1:p1")
        .stdin(claude_payload(CLAUDE_ID))
        .output();
    assert_silent_success(&out, "claude report");

    let req = server.only_request();
    assert_eq!(req.method, "pane.report_agent_session");
    let p = &req.params;
    assert_eq!(p["pane"], "w1:p1", "params: {p}");
    assert_eq!(p["agent"], "claude", "params: {p}");
    assert_eq!(p["session"], CLAUDE_ID, "params: {p}");
    assert_eq!(p["session_ref"], CLAUDE_ID, "params: {p}");
    assert_eq!(
        resume_of(p),
        Some(vec![
            "claude".to_string(),
            "--resume".to_string(),
            CLAUDE_ID.to_string()
        ]),
        "params: {p}"
    );
}

#[test]
fn hook_reports_codex_session_id_field() {
    let server = Recorder::start(true);
    let id = "019a2b3c-codex.session_1";
    let out = Run::new(hook_args("codex"), &server.pipe)
        .pane("w2:p3")
        .stdin(json!({ "session_id": id, "cwd": r"C:\demo" }).to_string())
        .output();
    assert_silent_success(&out, "codex report");
    let req = server.only_request();
    let p = &req.params;
    assert_eq!(p["pane"], "w2:p3", "params: {p}");
    assert_eq!(p["agent"], "codex");
    assert_eq!(p["session"], id);
    assert_eq!(p["session_ref"], id);
    assert_eq!(
        resume_of(p),
        Some(vec![
            "codex".to_string(),
            "resume".to_string(),
            id.to_string()
        ])
    );
}

#[test]
fn hook_reports_copilot_session_id_camel_case_field() {
    let server = Recorder::start(true);
    let id = "cop-1234";
    let out = Run::new(hook_args("copilot"), &server.pipe)
        .pane("w1:p1")
        .stdin(json!({ "session_id": "wrong-field", "sessionId": id }).to_string())
        .output();
    assert_silent_success(&out, "copilot report");
    let req = server.only_request();
    let p = &req.params;
    assert_eq!(p["agent"], "copilot");
    assert_eq!(p["session"], id, "copilot reads sessionId: {p}");
    assert_eq!(
        resume_of(p),
        Some(vec!["copilot".to_string(), format!("--resume={id}")])
    );
}

#[test]
fn hook_reports_antigravity_conversation_id_field() {
    let server = Recorder::start(true);
    let id = "conv:abc-1";
    let out = Run::new(hook_args("antigravity"), &server.pipe)
        .pane("w1:p1")
        .stdin(json!({ "conversationId": id }).to_string())
        .output();
    assert_silent_success(&out, "antigravity report");
    let req = server.only_request();
    let p = &req.params;
    assert_eq!(p["agent"], "antigravity");
    assert_eq!(p["session"], id);
    assert_eq!(
        resume_of(p),
        Some(vec![
            "agy".to_string(),
            "--conversation".to_string(),
            id.to_string()
        ])
    );
}

#[test]
fn hook_antigravity_env_var_wins_over_stdin() {
    let server = Recorder::start(true);
    let out = Run::new(hook_args("antigravity"), &server.pipe)
        .pane("w1:p1")
        .env("ANTIGRAVITY_CONVERSATION_ID", "from-env-1")
        .stdin(json!({ "conversationId": "from-stdin-1" }).to_string())
        .output();
    assert_silent_success(&out, "antigravity env");
    let req = server.only_request();
    assert_eq!(
        req.params["session"], "from-env-1",
        "params: {}",
        req.params
    );
}

#[test]
fn hook_antigravity_env_var_works_without_stdin() {
    let server = Recorder::start(true);
    let out = Run::new(hook_args("antigravity"), &server.pipe)
        .pane("w1:p1")
        .env("ANTIGRAVITY_CONVERSATION_ID", "env-only-7")
        .output();
    assert_silent_success(&out, "antigravity env only");
    let req = server.only_request();
    assert_eq!(req.params["session"], "env-only-7");
}

#[test]
fn hook_empty_session_env_falls_back_to_stdin() {
    let server = Recorder::start(true);
    let out = Run::new(hook_args("antigravity"), &server.pipe)
        .pane("w1:p1")
        .env("ANTIGRAVITY_CONVERSATION_ID", "")
        .stdin(json!({ "conversationId": "stdin-fallback" }).to_string())
        .output();
    assert_silent_success(&out, "empty env falls back");
    let req = server.only_request();
    assert_eq!(req.params["session"], "stdin-fallback");
}

#[test]
fn hook_session_env_flag_names_the_variable() {
    let server = Recorder::start(true);
    let mut args = hook_args("claude");
    args.extend(["--session-env".to_string(), "MY_AGENT_SESSION".to_string()]);
    let out = Run::new(args, &server.pipe)
        .pane("w1:p1")
        .env("MY_AGENT_SESSION", "custom-env-id")
        .stdin(claude_payload(CLAUDE_ID))
        .output();
    assert_silent_success(&out, "--session-env");
    let req = server.only_request();
    assert_eq!(
        req.params["session"], "custom-env-id",
        "params: {}",
        req.params
    );
}

#[test]
fn hook_field_flags_override_default_fields_in_order() {
    let server = Recorder::start(true);
    let mut args = hook_args("claude");
    args.extend([
        "--field".to_string(),
        "missing".to_string(),
        "--field".to_string(),
        "thread".to_string(),
    ]);
    let out = Run::new(args, &server.pipe)
        .pane("w1:p1")
        .stdin(
            json!({ "session_id": "default-field", "missing": "", "thread": "thr-9" }).to_string(),
        )
        .output();
    assert_silent_success(&out, "--field");
    let req = server.only_request();
    assert_eq!(
        req.params["session"], "thr-9",
        "empty fields are skipped and defaults are replaced: {}",
        req.params
    );
}

#[test]
fn hook_invalid_id_sends_nothing_to_a_live_server() {
    let server = Recorder::start(true);
    let out = Run::new(hook_args("claude"), &server.pipe)
        .pane("w1:p1")
        .stdin(claude_payload("not valid!"))
        .output();
    assert_silent_success(&out, "invalid id with server");
    assert!(server.requests().is_empty(), "no request for an invalid id");
}

#[test]
fn hook_without_pane_sends_nothing_to_a_live_server() {
    let server = Recorder::start(true);
    let out = Run::new(hook_args("claude"), &server.pipe)
        .stdin(claude_payload(CLAUDE_ID))
        .output();
    assert_silent_success(&out, "no pane with server");
    assert!(
        server.requests().is_empty(),
        "no request without ATLASTERM_PANE"
    );
}

#[test]
fn hook_for_kind_without_resume_template_omits_resume_command() {
    let server = Recorder::start(true);
    let mut args: Vec<String> = [
        "pane",
        "report-agent-session",
        "--agent",
        "no-such-agent",
        "--stdin-json",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.extend(["--field".to_string(), "id".to_string()]);
    let out = Run::new(args, &server.pipe)
        .pane("w1:p1")
        .stdin(json!({ "id": "abc-1" }).to_string())
        .output();
    assert_silent_success(&out, "unknown kind");
    for req in server.requests() {
        assert!(
            !matches!(req.params.get("resume_command"), Some(v) if !v.is_null()),
            "no manifest means no resume_command: {}",
            req.params
        );
    }
}

// ---------------------------------------------------------------------------
// Non-hook `--session` path
// ---------------------------------------------------------------------------

fn session_args(kind: &str, id: &str) -> Vec<String> {
    vec![
        "pane".into(),
        "report-agent-session".into(),
        "--agent".into(),
        kind.into(),
        "--session".into(),
        id.into(),
        "--hook-marker".into(),
        format!("atlasterm-integration:{kind}:v1"),
    ]
}

#[test]
fn session_flag_sends_report_and_exits_zero() {
    let server = Recorder::start(true);
    let out = Run::new(session_args("claude", CLAUDE_ID), &server.pipe)
        .pane("w1:p1")
        .output();
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let req = server.only_request();
    assert_eq!(req.method, "pane.report_agent_session");
    assert_eq!(req.params["agent"], "claude", "params: {}", req.params);
    let session = req
        .params
        .get("session")
        .or_else(|| req.params.get("session_ref"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    assert_eq!(session, CLAUDE_ID, "params: {}", req.params);
}

#[test]
fn session_flag_without_server_reports_not_running() {
    let out = Run::new(session_args("claude", CLAUDE_ID), &absent_pipe())
        .pane("w1:p1")
        .output();
    assert_eq!(
        out.status.code(),
        Some(3),
        "stdout: {} stderr: {}",
        stdout(&out),
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("AtlasTerm is not running"),
        "stderr: {}",
        stderr(&out)
    );
}

#[test]
fn session_flag_missing_agent_is_usage_error() {
    let args: Vec<String> = ["pane", "report-agent-session", "--session", CLAUDE_ID]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let out = Run::new(args, &absent_pipe()).pane("w1:p1").output();
    assert_eq!(out.status.code(), Some(2), "stderr: {}", stderr(&out));
}

#[test]
fn session_flag_api_error_exits_one() {
    let server = Recorder::start(false);
    let out = Run::new(session_args("claude", CLAUDE_ID), &server.pipe)
        .pane("w1:p1")
        .output();
    assert_eq!(out.status.code(), Some(1), "stderr: {}", stderr(&out));
    assert!(
        stderr(&out).contains("not_found"),
        "stderr: {}",
        stderr(&out)
    );
}
