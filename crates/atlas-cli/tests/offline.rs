//! End-to-end tests for `atlas.exe` when AtlasTerm is not running.
//!
//! Each test points `LOCALAPPDATA` at a private temp dir and `ATLASTERM_SOCKET` at a pipe that
//! does not exist, seeds `AtlasTerm\sessions.db` through `SessionRegistry`, then runs the real
//! `atlas` binary.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use atlasterm_core::command_log::{CapturedOutput, CommandLogEvent};
use atlasterm_core::registry::{CommandLogLimits, SessionRegistry, SessionWorkspaceInfo};
use atlasterm_core::session::{PaneShellSpec, SessionModel, SessionStore};

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Env {
    root: PathBuf,
    pipe: String,
}

impl Env {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let tag = format!("{}-{nanos}-{n}", std::process::id());
        let root = std::env::temp_dir().join(format!("atlas-cli-offline-{tag}"));
        std::fs::create_dir_all(root.join("AtlasTerm")).expect("create temp data dir");
        Self {
            root,
            pipe: format!(r"\\.\pipe\atlasterm-test-absent-{tag}"),
        }
    }

    fn data_dir(&self) -> PathBuf {
        self.root.join("AtlasTerm")
    }

    fn db_path(&self) -> PathBuf {
        self.data_dir().join("sessions.db")
    }

    fn atlas(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_atlas"))
            .args(args)
            .env("LOCALAPPDATA", &self.root)
            .env("ATLASTERM_SOCKET", &self.pipe)
            .env_remove("ATLASTERM_PANE")
            .output()
            .expect("run atlas binary")
    }

    fn atlas_with_pane(&self, pane: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_atlas"))
            .args(args)
            .env("LOCALAPPDATA", &self.root)
            .env("ATLASTERM_SOCKET", &self.pipe)
            .env("ATLASTERM_PANE", pane)
            .output()
            .expect("run atlas binary")
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn workspace() -> SessionWorkspaceInfo {
    SessionWorkspaceInfo {
        name: "demo".into(),
        root: r"C:\demo".into(),
        repo_root: None,
        branch: None,
    }
}

/// Seeds one shell session with one logged command; returns the session id.
fn seed_session(db: &Path, pane_id: &str, title: &str, command: &str) -> String {
    let registry = SessionRegistry::open(db, CommandLogLimits::default()).expect("open registry");
    let id = registry.shell_started(
        pane_id,
        Some(pane_id),
        &["pwsh".to_string()],
        &workspace(),
        r"C:\demo",
        Some(title),
        false,
        1_700_000_000.0,
    );
    registry.command_log().append(
        &CommandLogEvent::CommandStarted {
            cmd: Some(command.to_string()),
            cwd: Some(r"C:\demo".into()),
            at: 1_700_000_001.0,
        },
        &id,
        true,
    );
    registry.command_log().append(
        &CommandLogEvent::CommandEnded {
            exit_code: Some(0),
            at: 1_700_000_002.0,
            output: CapturedOutput::empty(),
        },
        &id,
        true,
    );
    registry.command_log().flush();
    id
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn offline_sessions_list_json_lists_seeded_session() {
    let env = Env::new();
    let id = seed_session(&env.db_path(), "pane-a", "seeded title", "echo hello");

    let out = env.atlas(&["sessions", "list", "--json"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    let value: serde_json::Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {text}"));
    assert!(
        text.contains(&id),
        "output should list session {id}: {text}"
    );
    assert!(text.contains("seeded title"), "output: {text}");
    assert!(value.is_object() || value.is_array());
}

#[test]
fn offline_sessions_list_human_output_has_the_session() {
    let env = Env::new();
    let id = seed_session(&env.db_path(), "pane-a", "human title", "echo hello");

    let out = env.atlas(&["sessions", "list"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("human title"), "output: {text}");
    assert!(
        !text.trim_start().starts_with('{'),
        "human output must not be JSON"
    );
    assert!(text.contains(&id[..8]), "output should show an id: {text}");
}

#[test]
fn offline_sessions_list_with_no_database_exits_zero() {
    let env = Env::new();
    let out = env.atlas(&["sessions", "list", "--json"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
}

#[test]
fn offline_sessions_rename_persists() {
    let env = Env::new();
    let id = seed_session(&env.db_path(), "pane-a", "before", "echo hello");

    let out = env.atlas(&["sessions", "rename", &id, "x"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));

    let shown = env.atlas(&["sessions", "show", &id, "--json"]);
    assert_eq!(shown.status.code(), Some(0), "stderr: {}", stderr(&shown));
    let value: serde_json::Value = serde_json::from_str(&stdout(&shown)).expect("show is JSON");
    assert_eq!(value["title"], "x", "show output: {value}");
}

#[test]
fn offline_sessions_rename_accepts_id_prefix() {
    let env = Env::new();
    let id = seed_session(&env.db_path(), "pane-a", "before", "echo hello");
    let out = env.atlas(&["sessions", "rename", &id[..8], "prefixed"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
}

#[test]
fn offline_sessions_show_unknown_id_is_api_error() {
    let env = Env::new();
    seed_session(&env.db_path(), "pane-a", "t", "echo hello");
    let out = env.atlas(&["sessions", "show", "deadbeef-no-such-session"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("error: not_found"),
        "stderr: {}",
        stderr(&out)
    );
}

#[test]
fn offline_sessions_forget_removes_row() {
    let env = Env::new();
    let id = seed_session(&env.db_path(), "pane-a", "gone soon", "echo hello");
    let out = env.atlas(&["sessions", "forget", &id]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));

    let list = env.atlas(&["sessions", "list", "--json"]);
    assert_eq!(list.status.code(), Some(0));
    assert!(
        !stdout(&list).contains(&id),
        "forgotten session still listed"
    );
}

#[test]
fn offline_commands_session_json_lists_logged_command() {
    let env = Env::new();
    let id = seed_session(&env.db_path(), "pane-a", "t", "echo unique-marker-42");

    let out = env.atlas(&["commands", "--session", &id, "--json"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    serde_json::from_str::<serde_json::Value>(&text).expect("commands --json is JSON");
    assert!(text.contains("unique-marker-42"), "output: {text}");
}

#[test]
fn offline_commands_grep_filters_rows() {
    let env = Env::new();
    let id = seed_session(&env.db_path(), "pane-a", "t", "echo unique-marker-42");

    let hit = env.atlas(&["commands", "--session", &id, "--grep", "marker", "--json"]);
    assert_eq!(hit.status.code(), Some(0), "stderr: {}", stderr(&hit));
    assert!(stdout(&hit).contains("unique-marker-42"));

    let miss = env.atlas(&[
        "commands",
        "--session",
        &id,
        "--grep",
        "zzz-nothing",
        "--json",
    ]);
    assert_eq!(miss.status.code(), Some(0), "stderr: {}", stderr(&miss));
    assert!(!stdout(&miss).contains("unique-marker-42"));
}

#[test]
fn offline_commands_pane_public_id_resolves_through_session_json() {
    let env = Env::new();

    let model = SessionModel::fresh(
        r"C:\demo",
        PaneShellSpec::default(),
        std::sync::Arc::new(atlasterm_core::git::NoopGitProbe),
    );
    let session = model.snapshot();
    let pane_uuid = session
        .pane_by_public_id("w1:p1")
        .expect("fresh session has w1:p1")
        .id
        .clone();
    SessionStore::in_data_dir(env.data_dir())
        .save(&session)
        .expect("write session.json");
    seed_session(
        &env.db_path(),
        &pane_uuid,
        "pane session",
        "echo pane-marker-7",
    );

    let out = env.atlas(&["commands", "--pane", "w1:p1", "--json"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).contains("pane-marker-7"),
        "output: {}",
        stdout(&out)
    );
}

#[test]
fn offline_commands_default_pane_comes_from_env() {
    let env = Env::new();
    let model = SessionModel::fresh(
        r"C:\demo",
        PaneShellSpec::default(),
        std::sync::Arc::new(atlasterm_core::git::NoopGitProbe),
    );
    let session = model.snapshot();
    let pane_uuid = session.pane_by_public_id("w1:p1").unwrap().id.clone();
    SessionStore::in_data_dir(env.data_dir())
        .save(&session)
        .unwrap();
    seed_session(
        &env.db_path(),
        &pane_uuid,
        "pane session",
        "echo env-pane-marker",
    );

    let out = env.atlas_with_pane("w1:p1", &["commands", "--json"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).contains("env-pane-marker"),
        "output: {}",
        stdout(&out)
    );
}

#[test]
fn offline_sessions_resume_needs_the_app() {
    let env = Env::new();
    let id = seed_session(&env.db_path(), "pane-a", "t", "echo hello");
    let out = env.atlas(&["sessions", "resume", &id]);
    assert_eq!(out.status.code(), Some(3));
    assert!(
        stderr(&out).contains("AtlasTerm is not running"),
        "stderr: {}",
        stderr(&out)
    );
}

#[test]
fn offline_pane_list_needs_the_app() {
    let env = Env::new();
    let out = env.atlas(&["pane", "list"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(
        stderr(&out).contains("AtlasTerm is not running"),
        "stderr: {}",
        stderr(&out)
    );
}

#[test]
fn offline_server_ping_needs_the_app() {
    let env = Env::new();
    let out = env.atlas(&["server", "ping"]);
    assert_eq!(out.status.code(), Some(3));
}

#[test]
fn offline_events_subscribe_needs_the_app() {
    let env = Env::new();
    let out = env.atlas(&["events", "subscribe"]);
    assert_eq!(out.status.code(), Some(3));
}

#[test]
fn offline_saved_command_run_needs_the_app() {
    let env = Env::new();
    let out = env.atlas(&["commands", "run", "deploy"]);
    assert_eq!(out.status.code(), Some(3));
}

#[test]
fn offline_unknown_command_is_usage_error() {
    let env = Env::new();
    let out = env.atlas(&["frobnicate"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        !stderr(&out).trim().is_empty(),
        "usage errors print to stderr"
    );
    assert!(
        stdout(&out).is_empty(),
        "usage errors must not print to stdout"
    );
}

#[test]
fn offline_pane_command_without_pane_or_env_is_usage_error() {
    let env = Env::new();
    let out = env.atlas(&["pane", "read"]);
    assert_eq!(out.status.code(), Some(2), "stderr: {}", stderr(&out));
}

#[test]
fn offline_usage_error_does_not_need_the_pipe() {
    let env = Env::new();
    let out = env.atlas(&["sessions", "rename"]);
    assert_eq!(out.status.code(), Some(2), "stderr: {}", stderr(&out));
}

#[test]
fn offline_help_exits_zero_at_every_level() {
    let env = Env::new();
    for args in [
        vec!["--help"],
        vec!["help"],
        vec!["sessions", "--help"],
        vec!["pane", "--help"],
        vec!["commands", "--help"],
    ] {
        let out = env.atlas(&args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "args {args:?}: {}",
            stderr(&out)
        );
        let text = format!("{}{}", stdout(&out), stderr(&out));
        assert!(
            text.contains("Usage") || text.contains("usage"),
            "args {args:?}: {text}"
        );
    }
}

#[test]
fn offline_version_still_works() {
    let env = Env::new();
    for args in [vec!["--version"], vec!["version"]] {
        let out = env.atlas(&args);
        assert_eq!(out.status.code(), Some(0), "args {args:?}");
        assert!(
            stdout(&out).starts_with("atlas "),
            "stdout: {}",
            stdout(&out)
        );
    }
}
