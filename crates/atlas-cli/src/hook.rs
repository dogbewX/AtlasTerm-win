//! Silent `pane report-agent-session --stdin-json` hook mode. Never prints, never exits non-zero.

use std::collections::HashMap;
use std::io::{IsTerminal, Read};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use atlasterm_core::api::{ApiRequest, RequestId};
use atlasterm_core::integrations::{default_session_env, resume_command, session_id};
use atlasterm_win::pipe_client::PipeClient;
use serde_json::{json, Value};

const MAX_STDIN: u64 = 65_536;
const STDIN_WAIT: Duration = Duration::from_secs(2);
const REPLY_WAIT: Duration = Duration::from_secs(2);

/// True for `pane report-agent-session ... --stdin-json`.
pub fn is_hook_invocation(args: &[String]) -> bool {
    args.len() >= 2
        && args[0] == "pane"
        && args[1] == "report-agent-session"
        && args.iter().any(|a| a == "--stdin-json")
}

#[derive(Debug, Default)]
struct HookArgs {
    agent: Option<String>,
    fields: Vec<String>,
    session_env: Option<String>,
}

/// `--agent`, repeated `--field`, `--session-env` and `--hook-marker` (ignored). Other flags are
/// ignored too.
fn parse(args: &[String]) -> HookArgs {
    let mut out = HookArgs::default();
    let mut i = 2;
    while i < args.len() {
        let (name, inline) = match args[i].split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (args[i].as_str(), None),
        };
        let takes_value = matches!(
            name,
            "--agent" | "--field" | "--session-env" | "--hook-marker"
        );
        let value = if !takes_value || inline.is_some() {
            inline
        } else {
            i += 1;
            args.get(i).cloned()
        };
        match (name, value) {
            ("--agent", Some(v)) => out.agent = Some(v),
            ("--field", Some(v)) => out.fields.push(v),
            ("--session-env", Some(v)) => out.session_env = Some(v),
            _ => {}
        }
        i += 1;
    }
    out
}

/// Reads up to 64 KB of stdin on a reader thread, waiting at most 2 s. Empty on a terminal.
fn read_stdin() -> Vec<u8> {
    if std::io::stdin().is_terminal() {
        return Vec::new();
    }
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::stdin().lock().take(MAX_STDIN).read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    rx.recv_timeout(STDIN_WAIT).unwrap_or_default()
}

/// Runs hook mode. Always returns normally; the caller exits 0.
pub fn run(args: &[String]) {
    let pane = match std::env::var("ATLASTERM_PANE") {
        Ok(p) if !p.is_empty() => p,
        _ => return,
    };
    let parsed = parse(args);
    let Some(kind) = parsed.agent.filter(|k| !k.is_empty()) else {
        return;
    };
    let env: HashMap<String, String> = std::env::vars().collect();
    let session_env = parsed
        .session_env
        .as_deref()
        .or_else(|| default_session_env(&kind));
    let env_has_session = session_env
        .and_then(|name| env.get(name))
        .is_some_and(|v| !v.is_empty());
    let stdin = if env_has_session {
        Vec::new()
    } else {
        read_stdin()
    };
    let Some(id) = session_id(&stdin, &kind, &parsed.fields, session_env, &env) else {
        return;
    };

    let mut params = json!({
        "pane": pane,
        "agent": kind,
        "session": id,
        "session_ref": id,
    });
    if let Some(resume) = resume_command(&kind, &id) {
        params["resume_command"] = Value::from(resume);
    }
    let request = ApiRequest {
        id: RequestId::Int(1),
        method: "pane.report_agent_session".to_string(),
        params,
    };

    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        if let Ok(mut client) = PipeClient::connect(&atlasterm_win::default_pipe_path()) {
            let _ = client.send_request(&request);
        }
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(REPLY_WAIT);
}

#[cfg(test)]
mod unit {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn detects_and_parses_hook_args() {
        let a = args(
            "pane report-agent-session --agent claude --stdin-json --hook-marker \
             atlasterm-integration:claude:v1 --field x --field=y --session-env V --extra",
        );
        assert!(is_hook_invocation(&a));
        assert!(!is_hook_invocation(&args(
            "pane report-agent-session --agent claude --session s"
        )));
        let p = parse(&a);
        assert_eq!(p.agent.as_deref(), Some("claude"));
        assert_eq!(p.fields, ["x", "y"]);
        assert_eq!(p.session_env.as_deref(), Some("V"));
    }
}
