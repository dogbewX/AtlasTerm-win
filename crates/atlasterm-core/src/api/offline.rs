//! Offline `atlas` fallback: serves history and command-log reads straight from `sessions.db`.

use std::path::Path;

use serde_json::{json, Value};

use super::cli::CliCommand;
use super::formatter::CliOutputFormatter;
use super::wire::{ApiError, ApiErrorCode, ApiResponse, RequestId};
use crate::registry::types::SessionQuery;
use crate::registry::{CommandLogLimits, RegistryLookupError, SessionRegistry};
use crate::session::SessionStore;

pub const NOT_RUNNING_MESSAGE: &str = "AtlasTerm is not running";

/// Runs `command` against `db_path` without the app. Returns `(exit_code, output)`:
/// 0 ok, 1 API error, 3 not supported offline.
pub fn run_offline(
    command: &CliCommand,
    db_path: &Path,
    session_json_path: &Path,
) -> (i32, String) {
    const OFFLINE: &[&str] = &[
        "history.list",
        "history.get",
        "history.rename",
        "history.forget",
        "history.prune",
        "session.commands",
        "commands.search",
    ];
    if !OFFLINE.contains(&command.method.as_str()) {
        return (3, NOT_RUNNING_MESSAGE.to_string());
    }
    let registry = if db_path.is_file() {
        SessionRegistry::open(db_path, CommandLogLimits::default())
    } else {
        SessionRegistry::in_memory(CommandLogLimits::default())
    };
    let registry = match registry {
        Ok(r) => r,
        Err(e) => return (1, format!("error: io_error: {e}")),
    };
    match dispatch(command, &registry, session_json_path) {
        Ok(result) => {
            let response = ApiResponse::success(RequestId::Int(1), result);
            (0, CliOutputFormatter::format(&response, command))
        }
        Err(err) => (1, CliOutputFormatter::format_error(&err)),
    }
}

fn str_param<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(Value::as_str)
}

fn lookup(
    registry: &SessionRegistry,
    id: &str,
) -> Result<crate::registry::types::SessionRecord, ApiError> {
    registry.resolve_id_prefix(id).map_err(|e| match e {
        RegistryLookupError::NotFound => ApiError::not_found(format!("no session matches '{id}'")),
        RegistryLookupError::Ambiguous(ids) => ApiError::new(
            ApiErrorCode::Conflict,
            format!("'{id}' is ambiguous: {}", ids.join(", ")),
        ),
    })
}

fn record_json(record: &crate::registry::types::SessionRecord) -> Value {
    let mut v = serde_json::to_value(record).unwrap_or(Value::Null);
    if let Some(map) = v.as_object_mut() {
        map.insert("uuid".into(), json!(record.id));
    }
    v
}

fn dispatch(
    command: &CliCommand,
    registry: &SessionRegistry,
    session_json_path: &Path,
) -> Result<Value, ApiError> {
    let params = &command.params;
    match command.method.as_str() {
        "history.list" => {
            let mut q = SessionQuery::default();
            if let Some(agents) = params.get("agents").and_then(Value::as_array) {
                q.kinds = Some(
                    agents
                        .iter()
                        .filter_map(|a| a.as_str().map(String::from))
                        .collect(),
                );
            }
            q.workspace_root = str_param(params, "workspace").map(String::from);
            q.since = params.get("since").and_then(Value::as_f64);
            q.text = str_param(params, "text").map(String::from);
            q.only_open = params
                .get("only_open")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            q.only_resumable = params
                .get("only_resumable")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            q.limit = params
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let rows: Vec<Value> = registry.list(&q).iter().map(record_json).collect();
            Ok(json!({ "sessions": rows }))
        }
        "history.get" => Ok(record_json(&lookup(
            registry,
            str_param(params, "id").unwrap_or(""),
        )?)),
        "history.rename" => {
            let rec = lookup(registry, str_param(params, "id").unwrap_or(""))?;
            let title = str_param(params, "title").unwrap_or("");
            registry
                .rename(&rec.id, title)
                .map(|r| record_json(&r))
                .ok_or_else(|| ApiError::not_found("session not found"))
        }
        "history.forget" => {
            let rec = lookup(registry, str_param(params, "id").unwrap_or(""))?;
            Ok(json!({ "forgotten": registry.forget(&rec.id) }))
        }
        "history.prune" => {
            let before = params
                .get("before")
                .and_then(Value::as_f64)
                .ok_or_else(|| ApiError::invalid_params("missing before"))?;
            Ok(json!({ "pruned": registry.prune_sessions_older_than(before) }))
        }
        "session.commands" => {
            let limit = limit_param(params);
            let text = str_param(params, "text");
            let session_id = if let Some(s) = str_param(params, "session") {
                lookup(registry, s)?.id
            } else if let Some(p) = str_param(params, "pane") {
                let pane_id = resolve_pane(p, session_json_path)?;
                registry
                    .latest_shell_for_pane(&pane_id)
                    .map(|r| r.id)
                    .ok_or_else(|| ApiError::not_found(format!("no logged shell for pane '{p}'")))?
            } else {
                return Err(ApiError::invalid_params("session or pane required"));
            };
            let rows = registry
                .command_log()
                .commands(&session_id, limit, None, text);
            Ok(
                json!({ "commands": rows.iter().map(|r| command_json(r, params)).collect::<Vec<_>>() }),
            )
        }
        "commands.search" => {
            let rows = registry
                .command_log()
                .search(str_param(params, "text").unwrap_or(""), limit_param(params));
            let out: Vec<Value> = rows
                .iter()
                .map(|r| {
                    let mut v = command_json(&r.record, params);
                    if let Some(m) = v.as_object_mut() {
                        m.insert("sessionTitle".into(), json!(r.session_title));
                        m.insert("agentKind".into(), json!(r.agent_kind));
                        m.insert("workspaceName".into(), json!(r.workspace_name));
                    }
                    v
                })
                .collect();
            Ok(json!({ "commands": out }))
        }
        _ => Err(ApiError::new(
            ApiErrorCode::Unsupported,
            "unsupported offline",
        )),
    }
}

fn limit_param(params: &Value) -> usize {
    params
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(super::cli::DEFAULT_COMMANDS_LIMIT, |n| n as usize)
}

fn command_json(record: &crate::registry::types::ShellCommandRecord, params: &Value) -> Value {
    let mut v = serde_json::to_value(record).unwrap_or(Value::Null);
    if !params
        .get("output")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        if let Some(map) = v.as_object_mut() {
            map.remove("output");
        }
    }
    v
}

/// Maps a public pane id (`w1:p2`) to its internal UUID via a read-only `session.json`.
fn resolve_pane(pane: &str, session_json_path: &Path) -> Result<String, ApiError> {
    if super::PublicId::parse(pane).is_err() {
        return Ok(pane.to_string());
    }
    let dir = session_json_path.parent().unwrap_or_else(|| Path::new("."));
    let store = SessionStore::in_data_dir(dir);
    let mut session = store
        .load()
        .ok()
        .flatten()
        .ok_or_else(|| ApiError::not_found("no saved session to resolve pane ids"))?;
    session.assign_missing_public_ids();
    session
        .pane_by_public_id(pane)
        .map(|p| p.id.clone())
        .ok_or_else(|| ApiError::not_found(format!("pane '{pane}' not found")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(method: &str, params: Value) -> CliCommand {
        CliCommand {
            method: method.into(),
            params,
            json: true,
            is_subscription: false,
        }
    }

    #[test]
    fn resume_and_saved_need_the_app() {
        let tmp = Path::new("missing.db");
        for m in ["history.resume", "commands.saved.run", "pane.list"] {
            let (code, out) = run_offline(&cmd(m, json!({})), tmp, tmp);
            assert_eq!((code, out.as_str()), (3, NOT_RUNNING_MESSAGE));
        }
    }

    #[test]
    fn empty_db_lists_nothing() {
        let tmp = Path::new("missing.db");
        let (code, out) = run_offline(&cmd("history.list", json!({})), tmp, tmp);
        assert_eq!(code, 0);
        assert!(out.contains("sessions"));
    }

    #[test]
    fn unknown_session_is_api_error() {
        let tmp = Path::new("missing.db");
        let (code, out) = run_offline(&cmd("history.get", json!({"id": "deadbeef"})), tmp, tmp);
        assert_eq!(code, 1);
        assert!(out.starts_with("error: not_found"));
    }
}
