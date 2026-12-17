//! Human and JSON rendering of API results for `atlas` (port of `CLIOutputFormatter.swift`).

use serde_json::Value;

use super::cli::CliCommand;
use super::wire::{ApiError, ApiResponse};

const MAX_CELL: usize = 60;
const MAX_COLUMNS: usize = 7;
const PREFERRED_COLUMNS: &[&str] = &[
    "id",
    "name",
    "title",
    "label",
    "kind",
    "agentKind",
    "agent_kind",
    "state",
    "lastState",
    "status",
    "workspaceName",
    "cwd",
    "pid",
    "exe",
    "command",
];

pub struct CliOutputFormatter;

impl CliOutputFormatter {
    /// Renders a successful response. Failures render as `error: <code>: <message>`.
    pub fn format(response: &ApiResponse, command: &CliCommand) -> String {
        if let Some(err) = &response.error {
            return Self::format_error(err);
        }
        let result = response.result.clone().unwrap_or(Value::Null);
        if command.json {
            return serde_json::to_string_pretty(&result).unwrap_or_default();
        }
        format_human(&command.method, &result)
    }

    pub fn format_error(error: &ApiError) -> String {
        format!("error: {}: {}", error.code, error.message)
    }
}

fn format_human(method: &str, result: &Value) -> String {
    match method {
        "server.ping" => return "pong".into(),
        "server.version" => {
            let v = result.get("version").and_then(Value::as_str).unwrap_or("?");
            let p = result.get("protocol").map_or("?".to_string(), scalar);
            return format!("atlas {v} (protocol {p})");
        }
        "session.commands" | "commands.search" => {
            if let Some(rows) = array_field(result, "commands") {
                return format_commands(rows);
            }
        }
        "history.forget" => return flag_line(result, "forgotten", "forgotten", "not found"),
        "history.prune" => {
            let n = result.get("pruned").map_or("0".to_string(), scalar);
            return format!("pruned {n}");
        }
        "commands.saved.delete" => return flag_line(result, "deleted", "deleted", "not found"),
        "worktree.list" => {
            let rows = result
                .as_array()
                .or_else(|| array_field(result, "worktrees"));
            if let Some(rows) = rows {
                return format_worktrees(rows);
            }
        }
        "worktree.create" | "worktree.open" | "worktree.remove" => {
            return format_worktree_line(method, result)
        }
        _ => {}
    }
    match result {
        Value::Null => "ok".into(),
        Value::Array(rows) => format_array(method, rows),
        Value::Object(map) if map.is_empty() => "ok".into(),
        Value::Object(map) => {
            let arrays: Vec<(&String, &Vec<Value>)> = map
                .iter()
                .filter_map(|(k, v)| v.as_array().map(|a| (k, a)))
                .collect();
            if arrays.len() == 1 && map.values().all(|v| !v.is_object()) {
                return format_array(method, arrays[0].1);
            }
            format_object(map)
        }
        other => scalar(other),
    }
}

fn array_field<'a>(result: &'a Value, key: &str) -> Option<&'a Vec<Value>> {
    result.get(key).and_then(Value::as_array)
}

fn flag_line(result: &Value, key: &str, yes: &str, no: &str) -> String {
    if result.get(key).and_then(Value::as_bool).unwrap_or(false) {
        yes.into()
    } else {
        no.into()
    }
}

fn scalar(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::String(s) => s.clone(),
        Value::Array(a) if a.iter().all(|x| x.is_string() || x.is_number()) => {
            a.iter().map(scalar).collect::<Vec<_>>().join(" ")
        }
        other => other.to_string(),
    }
}

fn clip(s: &str) -> String {
    let one_line: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if one_line.chars().count() > MAX_CELL {
        let head: String = one_line.chars().take(MAX_CELL - 3).collect();
        format!("{head}...")
    } else {
        one_line
    }
}

fn format_object(map: &serde_json::Map<String, Value>) -> String {
    let width = map.keys().map(|k| k.chars().count()).max().unwrap_or(0);
    map.iter()
        .filter(|(k, _)| k.as_str() != "uuid")
        .map(|(k, v)| format!("{k:<width$}  {}", clip(&scalar(v))))
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_array(method: &str, rows: &[Value]) -> String {
    if rows.is_empty() {
        return "(none)".into();
    }
    if rows.iter().all(Value::is_string) {
        return rows.iter().map(scalar).collect::<Vec<_>>().join("\n");
    }
    let Some(first) = rows.iter().find_map(Value::as_object) else {
        return rows.iter().map(scalar).collect::<Vec<_>>().join("\n");
    };
    let mut cols: Vec<&str> = PREFERRED_COLUMNS
        .iter()
        .copied()
        .filter(|c| {
            first
                .get(*c)
                .is_some_and(|v| !v.is_object() && !v.is_array())
        })
        .collect();
    for (k, v) in first {
        if cols.len() >= MAX_COLUMNS {
            break;
        }
        if k != "uuid" && !cols.contains(&k.as_str()) && !v.is_object() && !v.is_array() {
            cols.push(k);
        }
    }
    cols.truncate(MAX_COLUMNS);
    let short_ids = method.starts_with("history.");
    let table: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            cols.iter()
                .map(|c| {
                    let text = row.get(*c).map_or("-".to_string(), scalar);
                    if short_ids && *c == "id" {
                        text.chars().take(8).collect()
                    } else {
                        clip(&text)
                    }
                })
                .collect()
        })
        .collect();
    let headers: Vec<String> = cols.iter().map(|c| c.to_uppercase()).collect();
    let widths: Vec<usize> = (0..cols.len())
        .map(|i| {
            table
                .iter()
                .map(|r| r[i].chars().count())
                .chain(std::iter::once(headers[i].chars().count()))
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: &[String]| {
        cells
            .iter()
            .zip(&widths)
            .map(|(c, w)| format!("{c:<w$}"))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_string()
    };
    let mut out = vec![line(&headers)];
    out.extend(table.iter().map(|r| line(r)));
    out.join("\n")
}

fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// Public id of a `section` / `pane` field that is either an object or a plain id.
fn entity_id(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o.get("id").and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
}

fn format_worktrees(rows: &[Value]) -> String {
    if rows.is_empty() {
        return "(none)".into();
    }
    let headers = ["PATH", "BRANCH", "HEAD", "SECTION"];
    let table: Vec<[String; 4]> = rows
        .iter()
        .map(|r| {
            let branch = match str_field(r, "branch") {
                Some(b) => b.to_string(),
                None if r.get("detached").and_then(Value::as_bool) == Some(true) => {
                    "(detached)".into()
                }
                None if r.get("is_bare").and_then(Value::as_bool) == Some(true) => "(bare)".into(),
                None => "-".into(),
            };
            let mut path = str_field(r, "path").unwrap_or("-").to_string();
            if r.get("is_main").and_then(Value::as_bool) == Some(true) {
                path.push_str(" (main)");
            }
            let head: String = str_field(r, "head")
                .unwrap_or("-")
                .chars()
                .take(7)
                .collect();
            let section = entity_id(r, "section").unwrap_or_else(|| "-".into());
            [path, branch, head, section]
        })
        .collect();
    let widths: Vec<usize> = (0..4)
        .map(|i| {
            table
                .iter()
                .map(|r| r[i].chars().count())
                .chain(std::iter::once(headers[i].len()))
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: &[String]| {
        cells
            .iter()
            .zip(&widths)
            .map(|(c, w)| format!("{c:<w$}"))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_string()
    };
    let mut out = vec![line(&headers.map(String::from))];
    out.extend(table.iter().map(|r| line(r)));
    out.join("\n")
}

fn format_worktree_line(method: &str, result: &Value) -> String {
    let path = str_field(result, "path").unwrap_or("-");
    let section = entity_id(result, "section");
    let pane = entity_id(result, "pane");
    match method {
        "worktree.create" => {
            let branch = str_field(result, "branch").unwrap_or("-");
            let mut line = format!("created {path} ({branch})");
            if let Some(s) = section {
                line.push_str(&format!(" section {s}"));
            }
            if let Some(p) = pane {
                line.push_str(&format!(" pane {p}"));
            }
            if let Some(b) = result.get("bootstrap").filter(|b| b.is_object()) {
                let count = |k: &str| b.get(k).and_then(Value::as_array).map_or(0, Vec::len);
                line.push_str(&format!(
                    "; bootstrap {} copied, {} linked, {} skipped",
                    count("copied"),
                    count("linked"),
                    count("skipped")
                ));
            }
            line
        }
        "worktree.open" => {
            let mut line = format!("opened {path}");
            if let Some(s) = section {
                line.push_str(&format!(" section {s}"));
            }
            if let Some(p) = pane {
                line.push_str(&format!(" pane {p}"));
            }
            line
        }
        _ => format!("removed {path} (branch kept)"),
    }
}

fn format_commands(rows: &[Value]) -> String {
    if rows.is_empty() {
        return "(none)".into();
    }
    let mut out = Vec::new();
    for row in rows {
        let seq = row.get("seq").map_or("-".to_string(), scalar);
        let exit = match row.get("exitCode") {
            Some(Value::Number(n)) => n.to_string(),
            _ => "-".into(),
        };
        let cmd = row.get("command").and_then(Value::as_str).unwrap_or("");
        out.push(format!("#{seq}  exit {exit}  {cmd}"));
        if let Some(text) = row.get("output").and_then(Value::as_str) {
            for l in text.lines() {
                out.push(format!("    {l}"));
            }
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::wire::RequestId;
    use serde_json::json;

    fn cmd(method: &str, json: bool) -> CliCommand {
        CliCommand {
            method: method.into(),
            params: json!({}),
            json,
            is_subscription: false,
        }
    }

    fn ok(v: Value) -> ApiResponse {
        ApiResponse::success(RequestId::Int(1), v)
    }

    #[test]
    fn json_mode_prints_pretty_result() {
        let out = CliOutputFormatter::format(&ok(json!({"a": 1})), &cmd("x.y", true));
        assert_eq!(out, "{\n  \"a\": 1\n}");
    }

    #[test]
    fn list_renders_aligned_table() {
        let r = ok(json!({"panes": [
            {"id": "w1:p1", "uuid": "u", "title": "shell", "cwd": "C:\\x"},
            {"id": "w1:p22", "uuid": "v", "title": "agent", "cwd": "C:\\y"},
        ]}));
        let out = CliOutputFormatter::format(&r, &cmd("pane.list", false));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "ID      TITLE  CWD");
        assert_eq!(lines[1], "w1:p1   shell  C:\\x");
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn worktree_list_renders_path_branch_head_section_table() {
        let r = ok(json!([
            {"path": "C:\\repo", "branch": "main", "head": "abcdef1234", "is_main": true,
             "section": {"id": "w1", "uuid": "u1"}},
            {"path": "C:\\wt\\a b", "branch": null, "head": "1234567890", "detached": true},
        ]));
        let out = CliOutputFormatter::format(&r, &cmd("worktree.list", false));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "PATH            BRANCH      HEAD     SECTION");
        assert_eq!(lines[1], "C:\\repo (main)  main        abcdef1  w1");
        assert_eq!(lines[2], "C:\\wt\\a b       (detached)  1234567  -");
    }

    #[test]
    fn worktree_mutations_print_one_line() {
        let created = ok(json!({"path": "C:\\wt\\x", "branch": "feat/x",
            "section": {"id": "w2"}, "pane": {"id": "w2:p1"}, "bootstrap": null}));
        assert_eq!(
            CliOutputFormatter::format(&created, &cmd("worktree.create", false)),
            "created C:\\wt\\x (feat/x) section w2 pane w2:p1"
        );
        let removed = ok(json!({"path": "C:\\wt\\x"}));
        assert_eq!(
            CliOutputFormatter::format(&removed, &cmd("worktree.remove", false)),
            "removed C:\\wt\\x (branch kept)"
        );
    }

    #[test]
    fn ping_and_error() {
        assert_eq!(
            CliOutputFormatter::format(&ok(json!({})), &cmd("server.ping", false)),
            "pong"
        );
        let err = ApiResponse::failure(None, ApiError::not_found("no pane"));
        assert_eq!(
            CliOutputFormatter::format(&err, &cmd("pane.get", false)),
            "error: not_found: no pane"
        );
    }
}
