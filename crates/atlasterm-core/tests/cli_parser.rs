//! Table test for `CliParser`: argv -> method/params across every command group.

use atlasterm_core::api::CliParser;
use serde_json::{json, Value};

const PANE: &str = "w1:p1";
const FIXED_NOW: f64 = 1_700_000_000.0;

struct Ok_ {
    argv: &'static [&'static str],
    method: &'static str,
    /// Subset of params that must match exactly.
    params: Value,
    json: bool,
    sub: bool,
}

fn ok(argv: &'static [&'static str], method: &'static str, params: Value) -> Ok_ {
    Ok_ {
        argv,
        method,
        params,
        json: false,
        sub: false,
    }
}

#[test]
fn cli_parser_table() {
    let env = [("ATLASTERM_PANE", PANE)];
    let mut cases = vec![
        ok(&["snapshot"], "session.snapshot", json!({})),
        ok(&["server", "version"], "server.version", json!({})),
        ok(&["server", "ping"], "server.ping", json!({})),
        ok(&["server", "schema"], "server.schema", json!({})),
        ok(&["ping"], "server.ping", json!({})),
        ok(
            &["section", "create", "Work", "--folder", "C:\\a"],
            "section.create",
            json!({"name": "Work", "default_folder": "C:\\a"}),
        ),
        ok(&["section", "list"], "section.list", json!({})),
        ok(
            &["section", "rename", "s1", "New"],
            "section.rename",
            json!({"section": "s1", "name": "New"}),
        ),
        ok(&["workspace", "list"], "workspace.list", json!({})),
        ok(
            &["workspace", "focus", "w1"],
            "workspace.focus",
            json!({"workspace": "w1"}),
        ),
        ok(&["tab", "create"], "tab.create", json!({})),
        ok(
            &["tab", "layout", "3", "--stacked"],
            "tab.layout",
            json!({"shape": 3, "stacked": true}),
        ),
        ok(
            &["tab", "move", "t1", "s1"],
            "tab.move",
            json!({"tab": "t1", "section": "s1"}),
        ),
        ok(
            &["tab", "fill", "2", "w1:p2"],
            "tab.fill_slot",
            json!({"slot": 2, "pane": "w1:p2"}),
        ),
        ok(&["pane", "split"], "pane.split", json!({"pane": PANE})),
        ok(&["pane", "read"], "pane.read", json!({"pane": PANE})),
        ok(
            &["pane", "run", "ls"],
            "pane.run",
            json!({"pane": PANE, "command": "ls"}),
        ),
        ok(
            &["pane", "send-keys", "ctrl+c"],
            "pane.send_keys",
            json!({"pane": PANE, "keys": "ctrl+c"}),
        ),
        ok(
            &["pane", "focus", "w1:p2"],
            "pane.focus",
            json!({"pane": "w1:p2"}),
        ),
        ok(&["ps"], "pane.processes", json!({"pane": PANE})),
        ok(&["ps", "w1:p3"], "pane.processes", json!({"pane": "w1:p3"})),
        ok(
            &["stop"],
            "pane.signal",
            json!({"pane": PANE, "signal": "interrupt"}),
        ),
        ok(
            &["stop", "--signal", "kill"],
            "pane.signal",
            json!({"pane": PANE, "signal": "kill"}),
        ),
        ok(
            &["stop", "w1:p2", "--signal", "terminate"],
            "pane.signal",
            json!({"pane": "w1:p2", "signal": "terminate"}),
        ),
        ok(&["agent", "list"], "agent.list", json!({})),
        ok(
            &["agent", "get", "w1:p2"],
            "agent.get",
            json!({"agent": "w1:p2"}),
        ),
        ok(
            &["agent", "read", "w1:p2"],
            "agent.read",
            json!({"agent": "w1:p2"}),
        ),
        ok(
            &["agent", "explain", "w1:p2"],
            "agent.explain",
            json!({"agent": "w1:p2"}),
        ),
        ok(
            &["agent", "send-keys", "w1:p2", "ctrl+c"],
            "agent.send_keys",
            json!({"agent": "w1:p2", "keys": "ctrl+c"}),
        ),
        ok(
            &["agent", "focus", "w1:p2"],
            "agent.focus",
            json!({"agent": "w1:p2"}),
        ),
        ok(
            &["agent", "start", "claude"],
            "agent.start",
            json!({"kind": "claude"}),
        ),
        ok(
            &["agent", "wait", "w1:p2"],
            "agent.wait",
            json!({"agent": "w1:p2"}),
        ),
        ok(
            &["agent", "rename", "w1:p2", "nm"],
            "agent.rename",
            json!({"agent": "w1:p2", "label": "nm"}),
        ),
        ok(
            &["sessions", "list", "--open"],
            "history.list",
            json!({"only_open": true}),
        ),
        ok(
            &["sessions", "show", "abc"],
            "history.get",
            json!({"id": "abc"}),
        ),
        ok(
            &["sessions", "rename", "abc", "T"],
            "history.rename",
            json!({"id": "abc", "title": "T"}),
        ),
        ok(
            &["sessions", "forget", "abc"],
            "history.forget",
            json!({"id": "abc"}),
        ),
        ok(
            &["sessions", "prune", "--older-than", "7d"],
            "history.prune",
            json!({"before": FIXED_NOW - 7.0 * 86_400.0}),
        ),
        ok(
            &["sessions", "resume", "abc", "--split"],
            "history.resume",
            json!({"id": "abc", "target": "split_right"}),
        ),
        ok(
            &["commands", "--last", "5", "--grep", "foo"],
            "commands.search",
            json!({"limit": 5, "text": "foo"}),
        ),
        ok(
            &["commands", "--session", "s1"],
            "session.commands",
            json!({"session": "s1", "limit": 20}),
        ),
        ok(
            &["commands", "--pane", "w1:p2"],
            "session.commands",
            json!({"pane": "w1:p2", "limit": 20}),
        ),
        ok(&["commands", "saved"], "commands.saved.list", json!({})),
        ok(
            &["commands", "save", "--name", "n", "--", "echo", "hi"],
            "commands.saved.save",
            json!({"name": "n", "scope": "all", "text": "echo hi"}),
        ),
        ok(
            &["commands", "delete", "id1"],
            "commands.saved.delete",
            json!({"id": "id1"}),
        ),
        ok(
            &["commands", "run", "n", "--enter"],
            "commands.saved.run",
            json!({"id": "n", "enter": true}),
        ),
        ok(
            &[
                "notify", "T", "--body", "B", "--sound", "done", "--pane", "w1:p2",
            ],
            "notification.show",
            json!({"title": "T", "body": "B", "sound": "done", "pane": "w1:p2"}),
        ),
        ok(
            &[
                "pane",
                "report-agent-session",
                "--agent",
                "claude",
                "--session",
                "s9",
                "--resume-command",
                "claude -r s9",
            ],
            "pane.report_agent_session",
            json!({"pane": PANE, "agent": "claude", "session": "s9", "resume_command": "claude -r s9"}),
        ),
    ];
    cases.push(Ok_ {
        json: true,
        ..ok(&["snapshot", "--json"], "session.snapshot", json!({}))
    });
    cases.push(Ok_ {
        sub: true,
        ..ok(
            &["events", "subscribe", "--filter", "pane.*"],
            "events.subscribe",
            json!({"filters": ["pane.*"]}),
        )
    });
    assert!(cases.len() >= 30);

    for c in &cases {
        let got = CliParser::parse_at(c.argv, &env, FIXED_NOW)
            .unwrap_or_else(|e| panic!("{:?}: {}", c.argv, e.message));
        assert_eq!(got.method, c.method, "{:?}", c.argv);
        for (k, v) in c.params.as_object().unwrap() {
            assert_eq!(&got.params[k], v, "{:?} param {k}", c.argv);
        }
        assert_eq!(got.json, c.json, "{:?} json", c.argv);
        assert_eq!(got.is_subscription, c.sub, "{:?} subscription", c.argv);
    }
}

#[test]
fn cli_parser_agent_prompt_takes_pane_and_text() {
    let env = [("ATLASTERM_PANE", PANE)];
    let c = CliParser::parse(&["agent", "prompt", "w1:p2", "hi there"], &env).unwrap();
    assert_eq!(c.method, "agent.prompt");
    assert_eq!(c.params["agent"], "w1:p2");
    assert_eq!(c.params["text"], "hi there");
}

#[test]
fn cli_parser_usage_errors() {
    let env = [("ATLASTERM_PANE", PANE)];
    let none: [(&str, &str); 0] = [];

    let e = CliParser::parse(&["pane", "read"], &none).unwrap_err();
    assert!(e.message.contains("ATLASTERM_PANE"), "{}", e.message);
    assert!(!e.is_help);

    let e = CliParser::parse(&["stop", "--signal", "bogus"], &env).unwrap_err();
    assert!(e.message.contains("--signal"), "{}", e.message);

    let e = CliParser::parse(&["bogus"], &env).unwrap_err();
    assert!(
        e.message.contains("Unknown command or area"),
        "{}",
        e.message
    );

    let e = CliParser::parse(&["pane", "bogus"], &env).unwrap_err();
    assert!(e.message.contains("Unknown verb"), "{}", e.message);

    assert!(CliParser::parse(&["--help"], &env).unwrap_err().is_help);
    assert!(CliParser::parse(&["pane", "-h"], &env).unwrap_err().is_help);
    assert!(CliParser::parse::<&str, _>(&[], &env).unwrap_err().is_help);
}

// ---------------------------------------------------------------------------
// Spec 06 (Phase 6C): `atlas worktree ...`.
// Filter: `cargo test -p atlasterm-core --test cli_parser worktree`.
// ---------------------------------------------------------------------------

/// Lower-cased, `\`-separated, without trailing separators or `\.\` segments.
fn norm_path(p: &str) -> String {
    let mut s = p.replace('/', "\\");
    while s.contains("\\.\\") {
        s = s.replace("\\.\\", "\\");
    }
    s.trim_end_matches('\\').to_ascii_lowercase()
}

fn cwd() -> String {
    std::env::current_dir().unwrap().to_string_lossy().into_owned()
}

fn cwd_join(rel: &str) -> String {
    format!("{}\\{rel}", cwd().trim_end_matches(['\\', '/']))
}

/// Which way a param is compared.
enum Want {
    Eq(Value),
    /// Absolute path equal (case/separator-insensitive) to this one.
    Path(String),
    /// Absent, null or `false`.
    FalseOrAbsent,
    /// Absent or null.
    Absent,
}

struct WtCase {
    argv: &'static [&'static str],
    method: &'static str,
    params: Vec<(&'static str, Want)>,
    json: bool,
}

fn wt(argv: &'static [&'static str], method: &'static str, params: Vec<(&'static str, Want)>) -> WtCase {
    WtCase { argv, method, params, json: false }
}

#[test]
fn cli_parser_worktree_table() {
    let env = [("ATLASTERM_PANE", PANE)];
    let cases = vec![
        WtCase {
            json: true,
            ..wt(
                &["worktree", "create", "feat/x", "--base", "main", "--agent", "claude", "--no-bootstrap", "--json"],
                "worktree.create",
                vec![
                    ("branch", Want::Eq(json!("feat/x"))),
                    ("base", Want::Eq(json!("main"))),
                    ("agent", Want::Eq(json!("claude"))),
                    ("bootstrap", Want::Eq(json!(false))),
                    ("repo", Want::Path(cwd())),
                    ("location", Want::Absent),
                ],
            )
        },
        wt(
            &["worktree", "create", "agent/claude-20261216-0918", "--bootstrap"],
            "worktree.create",
            vec![
                ("branch", Want::Eq(json!("agent/claude-20261216-0918"))),
                ("bootstrap", Want::Eq(json!(true))),
                ("repo", Want::Path(cwd())),
            ],
        ),
        wt(
            &["worktree", "create", "feat/y", "--repo", "C:\\src\\my repo", "--location", "D:\\trees\\y"],
            "worktree.create",
            vec![
                ("branch", Want::Eq(json!("feat/y"))),
                ("repo", Want::Path("C:\\src\\my repo".into())),
                ("location", Want::Path("D:\\trees\\y".into())),
                ("bootstrap", Want::Absent),
                ("agent", Want::Absent),
                ("base", Want::Absent),
            ],
        ),
        wt(
            &["worktree", "remove", ".\\wt", "--force"],
            "worktree.remove",
            vec![("path", Want::Path(cwd_join("wt"))), ("force", Want::Eq(json!(true)))],
        ),
        wt(
            &["worktree", "remove", "C:\\wt\\repo\\feat-x"],
            "worktree.remove",
            vec![("path", Want::Path("C:\\wt\\repo\\feat-x".into())), ("force", Want::FalseOrAbsent)],
        ),
        wt(&["worktree", "list"], "worktree.list", vec![("repo", Want::Path(cwd()))]),
        WtCase {
            json: true,
            ..wt(
                &["worktree", "list", "--repo", "C:\\src\\repo", "--json"],
                "worktree.list",
                vec![("repo", Want::Path("C:\\src\\repo".into()))],
            )
        },
        wt(
            &["worktree", "open", "C:\\a b", "--label", "X"],
            "worktree.open",
            vec![("path", Want::Eq(json!("C:\\a b"))), ("label", Want::Eq(json!("X")))],
        ),
        wt(
            &["worktree", "open", "sub\\dir"],
            "worktree.open",
            vec![("path", Want::Path(cwd_join("sub\\dir"))), ("label", Want::Absent)],
        ),
        WtCase {
            json: true,
            ..wt(
                &["worktree", "remove", "--json", "C:\\wt\\x"],
                "worktree.remove",
                vec![("path", Want::Path("C:\\wt\\x".into()))],
            )
        },
    ];
    assert!(cases.len() >= 8);

    for c in &cases {
        let got = CliParser::parse(c.argv, &env)
            .unwrap_or_else(|e| panic!("{:?}: {}", c.argv, e.message));
        assert_eq!(got.method, c.method, "{:?}", c.argv);
        assert_eq!(got.json, c.json, "{:?} json", c.argv);
        assert!(!got.is_subscription, "{:?}", c.argv);
        for (k, want) in &c.params {
            let v = &got.params[*k];
            match want {
                Want::Eq(expected) => assert_eq!(v, expected, "{:?} param {k}", c.argv),
                Want::Path(expected) => {
                    let s = v
                        .as_str()
                        .unwrap_or_else(|| panic!("{:?} param {k} not a string: {v}", c.argv));
                    assert!(
                        std::path::Path::new(s).is_absolute(),
                        "{:?} param {k} not absolute: {s}",
                        c.argv
                    );
                    assert_eq!(norm_path(s), norm_path(expected), "{:?} param {k}", c.argv);
                }
                Want::FalseOrAbsent => {
                    assert!(v.is_null() || v == &json!(false), "{:?} param {k}: {v}", c.argv)
                }
                Want::Absent => assert!(v.is_null(), "{:?} param {k} should be absent: {v}", c.argv),
            }
        }
    }
}

#[test]
fn cli_parser_worktree_usage_errors() {
    let env = [("ATLASTERM_PANE", PANE)];
    for argv in [
        &["worktree", "create"][..],
        &["worktree", "create", "--base", "main"][..],
        &["worktree", "remove"][..],
        &["worktree", "remove", "--force"][..],
        &["worktree", "open"][..],
        &["worktree", "open", "--label", "X"][..],
        &["worktree", "bogus"][..],
    ] {
        let e = CliParser::parse(argv, &env).expect_err(&format!("{argv:?} should be a usage error"));
        assert!(!e.is_help, "{argv:?} should be a usage error, not help");
        assert!(!e.message.trim().is_empty(), "{argv:?}");
    }
}

#[test]
fn cli_parser_worktree_help() {
    let env = [("ATLASTERM_PANE", PANE)];
    let top = CliParser::parse(&["--help"], &env).unwrap_err();
    assert!(top.message.contains("worktree"), "top-level help lacks worktree:\n{}", top.message);
    let e = CliParser::parse(&["worktree", "--help"], &env).unwrap_err();
    assert!(e.is_help);
    assert!(e.message.contains("worktree"), "{}", e.message);
    for verb in ["list", "create", "open", "remove"] {
        assert!(e.message.contains(verb), "worktree help lacks {verb}:\n{}", e.message);
    }
}
