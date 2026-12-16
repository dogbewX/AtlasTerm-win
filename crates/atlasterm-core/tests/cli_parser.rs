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
