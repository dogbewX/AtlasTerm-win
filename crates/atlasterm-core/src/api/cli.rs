//! `atlas` argument parser: argv -> JSON-RPC method + params (port of `CLIParser.swift`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use super::PublicId;

/// Rows `atlas commands` prints without `--last`.
pub const DEFAULT_COMMANDS_LIMIT: usize = 20;

pub const HELP_TEXT: &str = "\
Usage: atlas <area> <verb> [positionals...] [--flag value...] [--json]
       atlas snapshot
       atlas ps [<pane>]
       atlas stop [<pane>] [--signal interrupt|terminate|kill]
       atlas notify <title> [--body <body>] [--sound none|done|request] [--pane <id>]
       atlas commands [--session <id>|--pane <id>] [--last <n>] [--grep <text>] [--output]
       atlas commands saved [--session <id>|--pane <id>]
       atlas commands save --name <name> [--scope session|section|all] [--pane <id>] -- <text...>
       atlas commands delete <id>
       atlas commands run <name-or-id> [--pane <id>] [--enter]
       atlas ping
       atlas worktree list [--repo <path>]
       atlas worktree create <branch> [--repo <path>] [--base <b>] [--location <p>]
                             [--bootstrap|--no-bootstrap] [--agent <kind>]
       atlas worktree open <path> [--label <l>]
       atlas worktree remove <path> [--force]
       atlas integration status [--json]
       atlas integration install <kind>|--detected [--yes] [--json]
       atlas integration uninstall <kind> [--restore-backup] [--json]

Areas:
  server        ping, version, schema
  session       snapshot
  section       create <name> [--folder <path>], list, get [<section>], rename <section> <name>,
                set-default-folder <section> <path>, remove <section> [--move-to <section>], focus <section>
  workspace     create, list, get, focus, rename, close, reconcile [--dry-run]
  tab           create, list, get, focus, rename, close, move <tab> <section>, grid, zoom-out,
                layout <2|3|4> [--stacked], fill <slot> <pane> [--tab <id>], clear <slot> [--tab <id>]
  pane          run, read, split, zoom, process-info, processes, signal, send-text, send-keys,
                wait-for-output, neighbor, report-agent, report-agent-session, report-metadata,
                list, get, focus, rename, close
  agent         list, get, read, explain, prompt, wait, send-keys, focus, start, rename
  events        subscribe [--filter <pattern>]...
  notification  show <title> [--body <body>] [--sound <sound>]
  sessions      list [--agent <k>] [--workspace <path>] [--since 7d|24h|30m|YYYY-MM-DD] [--open]
                [--resumable] [--search <text>] [--limit <n>], show <id>, resume <id> [--split],
                rename <id> <title>, forget <id>, prune --older-than <7d|24h|30m|YYYY-MM-DD>
  worktree      list, create <branch>, open <path>, remove <path> [--force]
                (--repo defaults to the current directory; the branch is never deleted)

Options:
  --json        Output raw JSON result
  --help, -h    Show this help message

Pane commands default to $ATLASTERM_PANE when no pane is given.
sessions list|show|rename|forget|prune and commands work without AtlasTerm running.
Exit codes: 0 ok, 1 API error, 2 usage, 3 AtlasTerm not running.";

/// A parsed CLI command ready to be sent over the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct CliCommand {
    pub method: String,
    pub params: Value,
    pub json: bool,
    pub is_subscription: bool,
}

/// A usage error, or a help request (`is_help`), carrying the text to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError {
    pub message: String,
    pub is_help: bool,
}

impl UsageError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            is_help: false,
        }
    }

    fn help() -> Self {
        Self {
            message: HELP_TEXT.to_string(),
            is_help: true,
        }
    }
}

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for UsageError {}

/// Environment lookup used for `ATLASTERM_PANE`.
pub trait EnvSource {
    fn var(&self, key: &str) -> Option<String>;
}

impl<T: EnvSource + ?Sized> EnvSource for &T {
    fn var(&self, key: &str) -> Option<String> {
        (**self).var(key)
    }
}

impl<K: AsRef<str>, V: AsRef<str>, S> EnvSource for HashMap<K, V, S> {
    fn var(&self, key: &str) -> Option<String> {
        self.iter()
            .find(|(k, _)| k.as_ref() == key)
            .map(|(_, v)| v.as_ref().to_string())
    }
}

impl<K: AsRef<str>, V: AsRef<str>> EnvSource for BTreeMap<K, V> {
    fn var(&self, key: &str) -> Option<String> {
        self.iter()
            .find(|(k, _)| k.as_ref() == key)
            .map(|(_, v)| v.as_ref().to_string())
    }
}

impl<K: AsRef<str>, V: AsRef<str>> EnvSource for [(K, V)] {
    fn var(&self, key: &str) -> Option<String> {
        self.iter()
            .find(|(k, _)| k.as_ref() == key)
            .map(|(_, v)| v.as_ref().to_string())
    }
}

impl<K: AsRef<str>, V: AsRef<str>, const N: usize> EnvSource for [(K, V); N] {
    fn var(&self, key: &str) -> Option<String> {
        self[..].var(key)
    }
}

impl<K: AsRef<str>, V: AsRef<str>> EnvSource for Vec<(K, V)> {
    fn var(&self, key: &str) -> Option<String> {
        self[..].var(key)
    }
}

/// The process environment.
pub struct ProcessEnv;

impl EnvSource for ProcessEnv {
    fn var(&self, key: &str) -> Option<String> {
        std::env::var(key).ok()
    }
}

const BOOLEAN_FLAGS: &[&str] = &[
    "clear",
    "on",
    "off",
    "force",
    "open",
    "resumable",
    "new-tab",
    "split",
    "dry-run",
    "stacked",
    "output",
    "enter",
    "wait",
    "bootstrap",
    "no-bootstrap",
];

const PANE_SCOPED_VERBS: &[&str] = &[
    "read",
    "run",
    "send_text",
    "send_keys",
    "report_agent",
    "report_agent_session",
    "report_metadata",
    "zoom",
    "process_info",
    "processes",
    "signal",
    "split",
    "wait_for_output",
];

/// Pane verbs that cannot default to the focused pane.
const PANE_REQUIRED_VERBS: &[&str] = &[
    "read",
    "run",
    "send_text",
    "send_keys",
    "report_agent",
    "report_agent_session",
    "report_metadata",
    "wait_for_output",
];

pub struct CliParser;

impl CliParser {
    /// Parses `args` (without the program name) against the current time.
    pub fn parse<S: AsRef<str>, E: EnvSource + ?Sized>(
        args: &[S],
        env: &E,
    ) -> Result<CliCommand, UsageError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        Self::parse_at(args, env, now)
    }

    /// Like [`parse`](Self::parse) with an explicit `now` (unix seconds) for relative dates.
    pub fn parse_at<S: AsRef<str>, E: EnvSource + ?Sized>(
        args: &[S],
        env: &E,
        now: f64,
    ) -> Result<CliCommand, UsageError> {
        let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
        if args.is_empty() {
            return Err(UsageError::help());
        }
        let mut p = Parsed::default();
        let mut i = 0;
        while i < args.len() {
            let arg = args[i];
            if arg == "--" && p.words.first().is_some_and(|w| w == "commands") {
                p.trailing = Some(args[i + 1..].iter().map(|s| s.to_string()).collect());
                break;
            } else if arg == "--help" || arg == "-h" {
                return Err(UsageError::help());
            } else if arg == "--json" {
                p.json = true;
                i += 1;
            } else if let Some(name) = arg.strip_prefix("--") {
                if let Some((n, v)) = name.split_once('=') {
                    p.flags
                        .entry(n.to_string())
                        .or_default()
                        .push(v.to_string());
                    i += 1;
                } else if BOOLEAN_FLAGS.contains(&name) {
                    p.bools.insert(name.to_string());
                    i += 1;
                } else if i + 1 < args.len() && !args[i + 1].starts_with("--") {
                    p.flags
                        .entry(name.to_string())
                        .or_default()
                        .push(args[i + 1].to_string());
                    i += 2;
                } else {
                    return Err(UsageError::new(format!("Missing value for --{name}")));
                }
            } else {
                p.words.push(arg.to_string());
                i += 1;
            }
        }
        if p.words.is_empty() {
            return Err(UsageError::help());
        }
        let first = p.words[0].clone();
        let rest: Vec<String> = p.words[1..].to_vec();
        match first.as_str() {
            "help" => Err(UsageError::help()),
            "commands" => parse_commands(&p, rest),
            "sessions" => parse_sessions(&p, rest, now),
            "worktree" => parse_worktree(&p, rest),
            "snapshot" => finish(&p, env, "session", "snapshot", rest),
            "ps" => finish(&p, env, "pane", "processes", rest),
            "stop" => finish(&p, env, "pane", "signal", rest),
            "ping" => finish(&p, env, "server", "ping", rest),
            "notify" => finish(&p, env, "notification", "show", rest),
            area => {
                let Some(known) = known_verbs(area) else {
                    return Err(UsageError::new(format!(
                        "Unknown command or area: '{area}'\n\n{HELP_TEXT}"
                    )));
                };
                let Some(verb) = rest.first() else {
                    return Err(UsageError::new(format!(
                        "Missing verb for area '{area}'\n\n{HELP_TEXT}"
                    )));
                };
                if !known.contains(&verb.as_str()) {
                    return Err(UsageError::new(format!(
                        "Unknown verb '{verb}' for area '{area}'\n\n{HELP_TEXT}"
                    )));
                }
                finish(&p, env, area, verb, rest[1..].to_vec())
            }
        }
    }
}

#[derive(Default)]
struct Parsed {
    words: Vec<String>,
    flags: BTreeMap<String, Vec<String>>,
    bools: BTreeSet<String>,
    json: bool,
    trailing: Option<Vec<String>>,
}

fn known_verbs(area: &str) -> Option<&'static [&'static str]> {
    Some(match area {
        "server" => &["ping", "version", "schema"],
        "session" => &["snapshot"],
        "section" => &[
            "create",
            "list",
            "get",
            "rename",
            "set-default-folder",
            "set_default_folder",
            "remove",
            "focus",
        ],
        "workspace" => &[
            "create",
            "list",
            "get",
            "focus",
            "rename",
            "close",
            "reconcile",
        ],
        "tab" => &[
            "create", "list", "get", "focus", "rename", "close", "move", "grid", "zoom-out",
            "zoom_out", "layout", "fill", "clear",
        ],
        "pane" => &[
            "run",
            "read",
            "split",
            "zoom",
            "process-info",
            "process_info",
            "processes",
            "signal",
            "send-text",
            "send_text",
            "send-keys",
            "send_keys",
            "neighbor",
            "report-agent",
            "report_agent",
            "report-agent-session",
            "report_agent_session",
            "report-metadata",
            "report_metadata",
            "list",
            "get",
            "focus",
            "rename",
            "close",
            "wait-for-output",
            "wait_for_output",
        ],
        "agent" => &[
            "list",
            "get",
            "read",
            "explain",
            "prompt",
            "wait",
            "send-keys",
            "send_keys",
            "focus",
            "start",
            "rename",
        ],
        "events" => &["subscribe"],
        "notification" => &["show"],
        _ => return None,
    })
}

fn is_ref(s: &str) -> bool {
    PublicId::parse(s).is_ok() || uuid::Uuid::parse_str(s).is_ok()
}

fn s(v: &str) -> Value {
    Value::String(v.to_string())
}

fn set(params: &mut Map<String, Value>, key: &str, v: &str) {
    params.insert(key.to_string(), s(v));
}

fn missing(params: &Map<String, Value>, key: &str) -> bool {
    !params.contains_key(key)
}

/// Binds `[<pane>] <key>`: with one positional it is the pane only if it looks like an id.
fn pane_then(params: &mut Map<String, Value>, pos: &[String], key: &str) {
    match pos {
        [] => {}
        [a] => {
            if is_ref(a) {
                set(params, "pane", a);
            } else {
                set(params, key, a);
            }
        }
        [a, b, ..] => {
            set(params, "pane", a);
            set(params, key, b);
        }
    }
}

fn usage<T>(msg: impl Into<String>) -> Result<T, UsageError> {
    Err(UsageError::new(msg))
}

fn flag_value(v: &str) -> Value {
    if let Ok(n) = v.parse::<i64>() {
        json!(n)
    } else if let Ok(f) = v.parse::<f64>() {
        json!(f)
    } else {
        s(v)
    }
}

fn absolute_path(path: &str) -> String {
    let expanded = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            let home = std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_default();
            format!("{home}{rest}")
        }
        _ => path.to_string(),
    };
    let p = std::path::Path::new(&expanded);
    if p.is_absolute() || expanded.starts_with('/') || expanded.starts_with('\\') {
        return expanded;
    }
    match std::env::current_dir() {
        Ok(cwd) => {
            let joined = cwd.join(p);
            joined
                .to_string_lossy()
                .trim_end_matches(['/', '\\'])
                .to_string()
        }
        Err(_) => expanded,
    }
}

/// `Nd`, `Nh`, `Nm` before `now`, or `YYYY-MM-DD` at local midnight (unix seconds).
pub fn absolute_date(text: &str, now: f64) -> Option<f64> {
    if let (Some(unit), Some(amount)) = (
        text.chars().last(),
        text.get(..text.len().saturating_sub(1))
            .and_then(|n| n.parse::<u32>().ok()),
    ) {
        let secs = match unit {
            'd' => 86_400.0,
            'h' => 3600.0,
            'm' => 60.0,
            _ => return None,
        };
        return Some(now - f64::from(amount) * secs);
    }
    let parts: Vec<&str> = text.split('-').collect();
    if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
        return None;
    }
    let date = chrono::NaiveDate::from_ymd_opt(
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    )?;
    let midnight = date.and_hms_opt(0, 0, 0)?;
    let local = midnight.and_local_timezone(chrono::Local).earliest()?;
    Some(local.timestamp() as f64)
}

fn last<'a>(p: &'a Parsed, name: &str) -> Option<&'a String> {
    p.flags.get(name).and_then(|v| v.last())
}

fn parse_commands(p: &Parsed, positionals: Vec<String>) -> Result<CliCommand, UsageError> {
    if let Some(verb) = positionals.first() {
        if ["saved", "save", "delete", "run"].contains(&verb.as_str()) {
            return parse_saved(p, verb, &positionals[1..]);
        }
        return usage(format!("Unexpected argument '{verb}' for 'commands'"));
    }
    if p.trailing.is_some() {
        return usage("Unexpected argument '--' for 'commands'");
    }
    let session = last(p, "session");
    let pane = last(p, "pane");
    if session.is_some() && pane.is_some() {
        return usage("Use either --session or --pane, not both");
    }
    let mut limit = DEFAULT_COMMANDS_LIMIT as i64;
    if let Some(n) = last(p, "last") {
        match n.parse::<i64>() {
            Ok(v) if v >= 0 => limit = v,
            _ => return usage("--last must be a number"),
        }
    }
    let grep = last(p, "grep");
    let mut params = Map::new();
    let method = if session.is_some() || pane.is_some() {
        if let Some(v) = session {
            set(&mut params, "session", v);
        }
        if let Some(v) = pane {
            set(&mut params, "pane", v);
        }
        if let Some(g) = grep {
            set(&mut params, "text", g);
        }
        "session.commands"
    } else {
        set(&mut params, "text", grep.map_or("", String::as_str));
        "commands.search"
    };
    params.insert("limit".into(), json!(limit));
    if p.bools.contains("output") {
        params.insert("output".into(), json!(true));
    }
    Ok(cmd(method, params, p.json))
}

fn cmd(method: &str, params: Map<String, Value>, json: bool) -> CliCommand {
    CliCommand {
        method: method.to_string(),
        params: Value::Object(params),
        json,
        is_subscription: method == "events.subscribe",
    }
}

fn parse_saved(p: &Parsed, verb: &str, pos: &[String]) -> Result<CliCommand, UsageError> {
    let allowed: &[&str] = match verb {
        "saved" => &["session", "pane"],
        "save" => &["name", "scope", "pane"],
        "delete" => &[],
        _ => &["pane", "enter"],
    };
    for name in p.flags.keys().chain(p.bools.iter()) {
        if !allowed.contains(&name.as_str()) {
            return usage(format!("Unknown option '--{name}' for 'commands {verb}'"));
        }
    }
    if verb != "save" && p.trailing.is_some() {
        return usage(format!("Unexpected argument '--' for 'commands {verb}'"));
    }
    let mut params = Map::new();
    if let Some(v) = last(p, "pane") {
        set(&mut params, "pane", v);
    }
    match verb {
        "saved" => {
            if let Some(extra) = pos.first() {
                return usage(format!(
                    "Unexpected argument '{extra}' for 'commands saved'"
                ));
            }
            if let Some(v) = last(p, "session") {
                if !missing(&params, "pane") {
                    return usage("Use either --session or --pane, not both");
                }
                set(&mut params, "session", v);
            }
            Ok(cmd("commands.saved.list", params, p.json))
        }
        "save" => {
            if let Some(extra) = pos.first() {
                return usage(format!(
                    "Unexpected argument '{extra}' for 'commands save'; put the text after --"
                ));
            }
            let Some(name) = last(p, "name").filter(|n| !n.is_empty()) else {
                return usage("Missing required --name for 'commands save'");
            };
            let scope = last(p, "scope").map_or("all", String::as_str);
            if !["session", "section", "all"].contains(&scope) {
                return usage("--scope must be session, section or all");
            }
            let text = p.trailing.clone().unwrap_or_default().join(" ");
            if text.trim().is_empty() {
                return usage(
                    "Missing command text: atlas commands save --name <name> -- <text...>",
                );
            }
            set(&mut params, "name", name);
            set(&mut params, "scope", scope);
            set(&mut params, "text", &text);
            Ok(cmd("commands.saved.save", params, p.json))
        }
        _ => {
            let Some(target) = pos.first() else {
                return usage(if verb == "delete" {
                    "Missing saved command: atlas commands delete <id>"
                } else {
                    "Missing saved command: atlas commands run <name-or-id> [--enter]"
                });
            };
            if let Some(extra) = pos.get(1) {
                return usage(format!(
                    "Unexpected argument '{extra}' for 'commands {verb}'"
                ));
            }
            set(&mut params, "id", target);
            if verb == "run" {
                params.insert("enter".into(), json!(p.bools.contains("enter")));
                Ok(cmd("commands.saved.run", params, p.json))
            } else {
                Ok(cmd("commands.saved.delete", params, p.json))
            }
        }
    }
}

fn parse_sessions(p: &Parsed, pos: Vec<String>, now: f64) -> Result<CliCommand, UsageError> {
    let Some(verb) = pos.first().cloned() else {
        return usage(format!("Missing verb for area 'sessions'\n\n{HELP_TEXT}"));
    };
    let pos = &pos[1..];
    let mut params = Map::new();
    let method = match verb.as_str() {
        "list" => {
            if let Some(agents) = p.flags.get("agent") {
                params.insert("agents".into(), json!(agents));
            }
            if let Some(w) = last(p, "workspace") {
                set(&mut params, "workspace", &absolute_path(w));
            }
            if let Some(since) = last(p, "since") {
                let Some(d) = absolute_date(since, now) else {
                    return usage("--since must be Nd, Nh, Nm or YYYY-MM-DD");
                };
                params.insert("since".into(), json!(d));
            }
            if let Some(t) = last(p, "search") {
                set(&mut params, "text", t);
            }
            if p.bools.contains("open") {
                params.insert("only_open".into(), json!(true));
            }
            if p.bools.contains("resumable") {
                params.insert("only_resumable".into(), json!(true));
            }
            if let Some(l) = last(p, "limit") {
                match l.parse::<u32>() {
                    Ok(n) => params.insert("limit".into(), json!(n)),
                    Err(_) => return usage("--limit must be a number"),
                };
            }
            "history.list"
        }
        "show" | "forget" | "resume" => {
            let Some(id) = pos.first() else {
                return usage(format!("Missing id for 'sessions {verb}'"));
            };
            set(&mut params, "id", id);
            if verb == "resume" {
                let target = if p.bools.contains("split") {
                    "split_right"
                } else {
                    "new_tab"
                };
                set(&mut params, "target", target);
                if let Some(w) = last(p, "workspace") {
                    set(&mut params, "workspace", w);
                }
            }
            match verb.as_str() {
                "show" => "history.get",
                "forget" => "history.forget",
                _ => "history.resume",
            }
        }
        "rename" => {
            let Some(id) = pos.first() else {
                return usage("Missing id for 'sessions rename'");
            };
            if pos.len() < 2 {
                return usage("Missing title for 'sessions rename'");
            }
            set(&mut params, "id", id);
            set(&mut params, "title", &pos[1..].join(" "));
            "history.rename"
        }
        "prune" => {
            let Some(older) = last(p, "older-than") else {
                return usage("Missing --older-than for 'sessions prune'");
            };
            let Some(d) = absolute_date(older, now) else {
                return usage("--older-than must be Nd, Nh, Nm or YYYY-MM-DD");
            };
            params.insert("before".into(), json!(d));
            "history.prune"
        }
        other => {
            return usage(format!(
                "Unknown verb '{other}' for area 'sessions'\n\n{HELP_TEXT}"
            ))
        }
    };
    Ok(cmd(method, params, p.json))
}

/// Absolute form of `path` against the process cwd, with `.` components dropped.
fn resolve_cwd_path(path: &str) -> String {
    let abs = absolute_path(path);
    let cleaned: std::path::PathBuf = std::path::Path::new(&abs)
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    let out = cleaned.to_string_lossy().into_owned();
    if out.is_empty() {
        abs
    } else {
        out
    }
}

fn parse_worktree(p: &Parsed, pos: Vec<String>) -> Result<CliCommand, UsageError> {
    let Some(verb) = pos.first().cloned() else {
        return usage(format!("Missing verb for area 'worktree'\n\n{HELP_TEXT}"));
    };
    let pos = &pos[1..];
    let allowed: &[&str] = match verb.as_str() {
        "list" => &["repo"],
        "create" => &[
            "repo",
            "base",
            "location",
            "bootstrap",
            "no-bootstrap",
            "agent",
        ],
        "open" => &["label"],
        "remove" => &["force"],
        other => {
            return usage(format!(
                "Unknown verb '{other}' for area 'worktree'\n\n{HELP_TEXT}"
            ))
        }
    };
    for name in p.flags.keys().chain(p.bools.iter()) {
        if !allowed.contains(&name.as_str()) {
            return usage(format!("Unknown option '--{name}' for 'worktree {verb}'"));
        }
    }
    let mut params = Map::new();
    let repo = |params: &mut Map<String, Value>| {
        let r = last(p, "repo").map_or(".", String::as_str);
        set(params, "repo", &resolve_cwd_path(r));
    };
    let method = match verb.as_str() {
        "list" => {
            if !pos.is_empty() {
                return usage(format!(
                    "Unexpected argument '{}' for 'worktree list'",
                    pos[0]
                ));
            }
            repo(&mut params);
            "worktree.list"
        }
        "create" => {
            let Some(branch) = pos.first() else {
                return usage("Missing branch for 'worktree create'");
            };
            if pos.len() > 1 {
                return usage(format!(
                    "Unexpected argument '{}' for 'worktree create'",
                    pos[1]
                ));
            }
            if p.bools.contains("bootstrap") && p.bools.contains("no-bootstrap") {
                return usage("Use either --bootstrap or --no-bootstrap, not both");
            }
            set(&mut params, "branch", branch);
            repo(&mut params);
            if let Some(b) = last(p, "base") {
                set(&mut params, "base", b);
            }
            if let Some(l) = last(p, "location") {
                set(&mut params, "location", &resolve_cwd_path(l));
            }
            if p.bools.contains("bootstrap") {
                params.insert("bootstrap".into(), json!(true));
            } else if p.bools.contains("no-bootstrap") {
                params.insert("bootstrap".into(), json!(false));
            }
            if let Some(a) = last(p, "agent") {
                set(&mut params, "agent", a);
            }
            "worktree.create"
        }
        _ => {
            if pos.is_empty() {
                return usage(format!("Missing path for 'worktree {verb}'"));
            }
            set(&mut params, "path", &resolve_cwd_path(&pos.join(" ")));
            if verb == "open" {
                if let Some(l) = last(p, "label") {
                    set(&mut params, "label", l);
                }
                "worktree.open"
            } else {
                if p.bools.contains("force") {
                    params.insert("force".into(), json!(true));
                }
                "worktree.remove"
            }
        }
    };
    Ok(cmd(method, params, p.json))
}

fn finish<E: EnvSource + ?Sized>(
    p: &Parsed,
    env: &E,
    area: &str,
    verb: &str,
    pos: Vec<String>,
) -> Result<CliCommand, UsageError> {
    let verb_snake = verb.replace('-', "_");
    let mut method = format!("{area}.{verb_snake}");
    if area == "tab" && (verb_snake == "fill" || verb_snake == "clear") {
        method = format!("tab.{verb_snake}_slot");
    }
    let mut params = Map::new();

    for (flag, values) in &p.flags {
        let snake = flag.replace('-', "_");
        let Some(lastv) = values.last() else { continue };
        match flag.as_str() {
            "timeout" => {
                let Ok(secs) = lastv.parse::<f64>() else {
                    return usage("--timeout must be a number of seconds");
                };
                if !secs.is_finite() || !(0.0..=86_400.0).contains(&secs) {
                    return usage("--timeout must be between 0 and 86400 seconds");
                }
                params.insert("timeout_ms".into(), json!((secs * 1000.0) as i64));
            }
            "filter" => {
                params.insert("filters".into(), json!(values));
            }
            "session" => {
                set(&mut params, "session_ref", lastv);
                set(&mut params, "session", lastv);
            }
            _ => {
                params.insert(snake, flag_value(lastv));
            }
        }
    }
    for flag in &p.bools {
        match flag.as_str() {
            "on" => {
                params.insert("on".into(), json!(true));
            }
            "off" => {
                params.insert("on".into(), json!(false));
            }
            other => {
                params.insert(other.replace('-', "_"), json!(true));
            }
        }
    }

    let first = pos.first().cloned();
    match (area, verb_snake.as_str()) {
        ("pane", "run") => {
            pane_then(&mut params, &pos, "command");
            if missing(&params, "command") {
                return usage("Missing command for 'pane run'");
            }
        }
        ("pane", "send_text") => {
            pane_then(&mut params, &pos, "text");
            if missing(&params, "text") {
                return usage("Missing text for 'pane send-text'");
            }
        }
        ("pane", "send_keys") => {
            pane_then(&mut params, &pos, "keys");
            if missing(&params, "keys") {
                return usage("Missing keys for 'pane send-keys'");
            }
        }
        ("pane", "wait_for_output") => {
            pane_then(&mut params, &pos, "pattern");
            if missing(&params, "pattern") && missing(&params, "text") {
                return usage("Missing pattern for 'pane wait-for-output'");
            }
        }
        ("pane", "split") => {
            pane_then(&mut params, &pos, "direction");
            if let Some(d) = params.get("direction").and_then(Value::as_str) {
                if !["right", "down"].contains(&d) {
                    return usage("Direction must be right or down");
                }
            }
        }
        ("pane", "rename") => pane_then(&mut params, &pos, "title"),
        ("pane", "neighbor") => pane_then(&mut params, &pos, "direction"),
        ("pane", _) => {
            if let Some(f) = &first {
                if is_ref(f) && missing(&params, "pane") {
                    set(&mut params, "pane", f);
                }
            }
            if verb_snake == "report_agent_session" {
                if missing(&params, "agent") {
                    return usage("Missing --agent for 'pane report-agent-session'");
                }
                if missing(&params, "session") {
                    return usage("Missing --session for 'pane report-agent-session'");
                }
            }
            if verb_snake == "signal" {
                let sig = params
                    .get("signal")
                    .and_then(Value::as_str)
                    .unwrap_or("interrupt")
                    .to_string();
                if !["interrupt", "terminate", "kill"].contains(&sig.as_str()) {
                    return usage("--signal must be interrupt, terminate or kill");
                }
                set(&mut params, "signal", &sig);
            }
        }
        ("agent", "wait") => {
            if let Some(f) = &first {
                if missing(&params, "agent") {
                    set(&mut params, "agent", f);
                }
            }
            if missing(&params, "agent") {
                return usage("Missing agent identifier for 'agent wait'");
            }
            if let Some(st) = params.get("state").and_then(Value::as_str) {
                if !["done", "blocked", "idle"].contains(&st) {
                    return usage("--state must be done, blocked or idle");
                }
            }
        }
        ("agent", "prompt") | ("agent", "send_keys") => {
            let key = if verb_snake == "prompt" {
                "text"
            } else {
                "keys"
            };
            match pos.as_slice() {
                [a, b, ..] => {
                    if missing(&params, "agent") {
                        set(&mut params, "agent", a);
                    }
                    if missing(&params, key) {
                        set(&mut params, key, b);
                    }
                }
                [a] => {
                    if missing(&params, "agent") {
                        set(&mut params, "agent", a);
                    } else if missing(&params, key) {
                        set(&mut params, key, a);
                    }
                }
                [] => {}
            }
            if missing(&params, "agent") {
                return usage(format!("Missing agent for 'agent {verb}'"));
            }
            if missing(&params, key) {
                return usage(if key == "text" {
                    "Missing prompt text for 'agent prompt'".to_string()
                } else {
                    "Missing keys for 'agent send-keys'".to_string()
                });
            }
        }
        ("agent", "rename") => {
            if let Some(f) = &first {
                if missing(&params, "agent") {
                    set(&mut params, "agent", f);
                }
            }
            if pos.len() > 1 && missing(&params, "label") {
                set(&mut params, "label", &pos[1..].join(" "));
            }
            if missing(&params, "agent") {
                return usage("Missing agent for 'agent rename'");
            }
        }
        ("agent", "start") => {
            if let Some(f) = &first {
                if missing(&params, "kind") {
                    set(&mut params, "kind", f);
                }
            }
        }
        ("agent", _) => {
            if let Some(f) = &first {
                if missing(&params, "agent") {
                    set(&mut params, "agent", f);
                }
            }
        }
        ("notification", "show") => {
            if let Some(f) = &first {
                if missing(&params, "title") {
                    set(&mut params, "title", f);
                }
            }
            if missing(&params, "title") {
                return usage("Missing title for 'notify'");
            }
            if let Some(snd) = params.get("sound").and_then(Value::as_str) {
                if !["none", "done", "request"].contains(&snd) {
                    return usage("--sound must be none, done or request");
                }
            }
        }
        ("workspace", v) => {
            if let Some(f) = &first {
                if missing(&params, "workspace") && v != "create" && v != "list" {
                    set(&mut params, "workspace", f);
                }
            }
            if v == "create" || v == "rename" {
                let name_pos = if v == "create" {
                    &pos[..]
                } else {
                    pos.get(1..).unwrap_or(&[])
                };
                if missing(&params, "name") && !name_pos.is_empty() {
                    set(&mut params, "name", &name_pos.join(" "));
                }
            }
        }
        ("section", _) => {
            if let Some(f) = params.remove("folder") {
                params.insert("default_folder".into(), f);
            }
            let mut rest = pos.iter();
            if verb_snake == "create" {
                if missing(&params, "name") {
                    if let Some(n) = rest.next() {
                        set(&mut params, "name", n);
                    }
                }
                if missing(&params, "name") {
                    return usage("Missing name for 'section create'");
                }
            } else if verb_snake != "list" {
                if missing(&params, "section") {
                    if let Some(n) = rest.next() {
                        set(&mut params, "section", n);
                    }
                }
                if verb_snake != "get" && missing(&params, "section") {
                    return usage(format!("Missing section for 'section {verb}'"));
                }
            }
            if verb_snake == "rename" {
                if missing(&params, "name") {
                    let name: Vec<&str> = rest.by_ref().map(String::as_str).collect();
                    if !name.is_empty() {
                        set(&mut params, "name", &name.join(" "));
                    }
                }
                if missing(&params, "name") {
                    return usage("Missing name for 'section rename'");
                }
            }
            if verb_snake == "set_default_folder" {
                if missing(&params, "default_folder") {
                    if let Some(n) = rest.next() {
                        set(&mut params, "default_folder", n);
                    }
                }
                if missing(&params, "default_folder") {
                    return usage("Missing folder for 'section set-default-folder'");
                }
            }
            if let Some(path) = params.get("default_folder").and_then(Value::as_str) {
                let abs = absolute_path(path);
                set(&mut params, "default_folder", &abs);
            }
            for key in ["section", "move_to"] {
                if let Some(Value::Number(n)) = params.get(key) {
                    let text = n.to_string();
                    set(&mut params, key, &text);
                }
            }
        }
        ("tab", "move") => {
            if let Some(f) = pos.first() {
                if missing(&params, "tab") {
                    set(&mut params, "tab", f);
                }
            }
            if let Some(f) = pos.get(1) {
                if missing(&params, "section") {
                    set(&mut params, "section", f);
                }
            }
            if missing(&params, "tab") {
                return usage("Missing tab for 'tab move'");
            }
            if missing(&params, "section") {
                return usage("Missing section for 'tab move'");
            }
        }
        ("tab", "get" | "focus" | "close" | "rename") => {
            if let Some(f) = &first {
                if missing(&params, "tab") {
                    set(&mut params, "tab", f);
                }
            }
            if verb_snake == "rename" && pos.len() > 1 && missing(&params, "title") {
                set(&mut params, "title", &pos[1..].join(" "));
            }
        }
        ("tab", "grid") => {
            if !pos.is_empty() && missing(&params, "panes") {
                params.insert("panes".into(), json!(pos));
            }
        }
        ("tab", "layout") => {
            if let Some(f) = &first {
                match f.parse::<i64>() {
                    Ok(n) if (2..=4).contains(&n) => {
                        params.insert("shape".into(), json!(n));
                    }
                    _ => return usage("Layout must be 2, 3 or 4"),
                }
            }
            if missing(&params, "shape") {
                return usage("Missing shape for 'tab layout'");
            }
        }
        ("tab", "fill" | "clear") => {
            if let Some(f) = &first {
                match f.parse::<i64>() {
                    Ok(n) => {
                        params.insert("slot".into(), json!(n));
                    }
                    Err(_) => return usage("Slot must be a number"),
                }
            }
            if verb_snake == "fill" {
                if let Some(pane) = pos.get(1) {
                    if missing(&params, "pane") {
                        set(&mut params, "pane", pane);
                    }
                }
            }
            if missing(&params, "slot") {
                return usage(format!("Missing slot for 'tab {verb_snake}'"));
            }
            if verb_snake == "fill" && missing(&params, "pane") {
                return usage("Missing pane for 'tab fill'");
            }
        }
        ("tab", "zoom_out") => {
            if let Some(f) = pos.first() {
                if missing(&params, "tab") {
                    set(&mut params, "tab", f);
                }
            }
            if let Some(f) = pos.get(1) {
                if missing(&params, "keep") {
                    set(&mut params, "keep", f);
                }
            }
        }
        _ => {}
    }

    if area == "pane"
        && PANE_SCOPED_VERBS.contains(&verb_snake.as_str())
        && missing(&params, "pane")
    {
        match env.var("ATLASTERM_PANE").filter(|v| !v.is_empty()) {
            Some(pane) => set(&mut params, "pane", &pane),
            None if PANE_REQUIRED_VERBS.contains(&verb_snake.as_str()) => {
                return usage(format!(
                    "Missing pane for 'pane {verb}': pass <pane> or run inside AtlasTerm (ATLASTERM_PANE)"
                ));
            }
            None => {}
        }
    }
    if method == "pane.report_agent" && missing(&params, "source") {
        set(&mut params, "source", "cli");
    }
    Ok(cmd(&method, params, p.json))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str], pane: Option<&str>) -> Result<CliCommand, UsageError> {
        let env: Vec<(&str, &str)> = pane.map(|v| ("ATLASTERM_PANE", v)).into_iter().collect();
        CliParser::parse(args, &env)
    }

    #[test]
    fn worktree_commands_resolve_paths_against_cwd() {
        let cwd = std::env::current_dir().unwrap();
        let c = p(&["worktree", "list"], None).unwrap();
        assert_eq!(c.method, "worktree.list");
        assert_eq!(c.params["repo"], json!(cwd.to_string_lossy()));

        let c = p(&["worktree", "remove", ".\\wt", "--force"], None).unwrap();
        assert_eq!(c.method, "worktree.remove");
        assert_eq!(c.params["path"], json!(cwd.join("wt").to_string_lossy()));
        assert_eq!(c.params["force"], json!(true));

        let c = p(
            &[
                "worktree",
                "create",
                "feat/x",
                "--base",
                "main",
                "--agent",
                "claude",
                "--no-bootstrap",
                "--json",
            ],
            None,
        )
        .unwrap();
        assert_eq!(c.method, "worktree.create");
        assert!(c.json);
        assert_eq!(c.params["branch"], json!("feat/x"));
        assert_eq!(c.params["base"], json!("main"));
        assert_eq!(c.params["agent"], json!("claude"));
        assert_eq!(c.params["bootstrap"], json!(false));

        let c = p(&["worktree", "open", "C:\\a b", "--label", "X"], None).unwrap();
        assert_eq!(c.params, json!({"path": "C:\\a b", "label": "X"}));

        assert!(p(&["worktree", "create"], None).is_err());
        assert!(p(&["worktree", "remove"], None).is_err());
        assert!(p(&["worktree", "open"], None).is_err());
    }

    #[test]
    fn env_pane_default_and_required() {
        let c = p(&["pane", "run", "ls"], Some("w1:p1")).unwrap();
        assert_eq!(c.method, "pane.run");
        assert_eq!(c.params["pane"], "w1:p1");
        assert_eq!(c.params["command"], "ls");
        assert!(p(&["pane", "run", "ls"], None).is_err());
    }

    #[test]
    fn stop_kill_and_commands() {
        let c = p(&["stop", "w1:p2", "--signal", "kill", "--json"], None).unwrap();
        assert_eq!((c.method.as_str(), c.json), ("pane.signal", true));
        assert_eq!(c.params["signal"], "kill");
        let c = p(&["commands", "--last", "5", "--grep", "foo"], None).unwrap();
        assert_eq!(c.method, "commands.search");
        assert_eq!(c.params["limit"], 5);
        assert!(p(&["--help"], None).unwrap_err().is_help);
    }
}
