//! `worktree.*` handlers over the host's [`WorktreeRuntime`].

use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::api::router::{
    locate_pane, pane_json, pbool, pstr, req_str, ws_json, ApiResult, ApiRouter,
};
use crate::api::runtime::{WorktreeCreateRequest, WorktreeRuntime, WorktreeRuntimeError};
use crate::api::session_events::diff_session_events;
use crate::api::wire::{ApiError, ApiErrorCode};
use crate::git::WorktreeError;
use crate::session::Session;

/// Maps a runtime failure to the API error contract.
pub fn worktree_api_error(err: WorktreeRuntimeError) -> ApiError {
    match err {
        WorktreeRuntimeError::NotFound(m) => ApiError::not_found(m),
        WorktreeRuntimeError::InvalidParams(m) => ApiError::invalid_params(m),
        WorktreeRuntimeError::Conflict(m) => ApiError::new(ApiErrorCode::Conflict, m),
        WorktreeRuntimeError::Git(e) => match e {
            WorktreeError::DirtyWorktree { .. }
            | WorktreeError::MainWorktree
            | WorktreeError::DestinationExists => {
                ApiError::new(ApiErrorCode::Conflict, e.to_string())
            }
            WorktreeError::InvalidBranch => ApiError::invalid_params(e.to_string()),
            WorktreeError::NotARepository => ApiError::not_found(e.to_string()),
            WorktreeError::GitNotFound => ApiError::new(ApiErrorCode::Unsupported, e.to_string()),
            WorktreeError::GitFailed { stderr, args } => {
                let msg = stderr.trim();
                let msg = if msg.is_empty() {
                    format!("git {} failed", args.join(" "))
                } else {
                    msg.to_string()
                };
                ApiError::new(ApiErrorCode::Conflict, msg)
            }
        },
    }
}

impl ApiRouter {
    fn worktree_runtime(&self) -> Result<&Arc<dyn WorktreeRuntime>, ApiError> {
        self.worktrees.as_ref().ok_or_else(|| {
            ApiError::new(ApiErrorCode::Unsupported, "worktrees arrive with spec 06")
        })
    }

    /// Runs `f` against the runtime, publishes session diff events and shapes the result.
    fn worktree_call(
        &self,
        f: impl FnOnce(&dyn WorktreeRuntime) -> Result<Value, WorktreeRuntimeError>,
    ) -> ApiResult {
        let rt = self.worktree_runtime()?;
        let before = self.session.snapshot();
        let raw = f(rt.as_ref()).map_err(worktree_api_error)?;
        let after = self.session.snapshot();
        for ev in diff_session_events(&before, &after) {
            self.hub().publish(ev);
        }
        Ok(shape(raw, &before, &after))
    }

    pub(super) fn worktree_list(&self, p: &Value) -> ApiResult {
        let repo = match pstr(p, &["repo", "path"]).filter(|s| !s.trim().is_empty()) {
            Some(r) => r.to_string(),
            None => {
                let s = self.session.snapshot();
                let focused = s
                    .focused_workspace_id
                    .as_deref()
                    .and_then(|id| s.workspaces.iter().find(|w| w.id == id))
                    .or_else(|| s.workspaces.first());
                focused
                    .map(|w| w.repo_root.clone().unwrap_or_else(|| w.root.clone()))
                    .filter(|r| !r.is_empty())
                    .ok_or_else(|| ApiError::invalid_params("Missing required 'repo' parameter"))?
            }
        };
        self.worktree_call(|rt| rt.list(&repo))
    }

    pub(super) fn worktree_create(&self, p: &Value) -> ApiResult {
        let repo = req_str(p, &["repo"])?.to_string();
        let branch = req_str(p, &["branch"])?.to_string();
        let opt = |keys: &[&str]| {
            pstr(p, keys)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
        };
        let request = WorktreeCreateRequest {
            repo,
            branch,
            base: opt(&["base"]),
            location: opt(&["location"]),
            bootstrap: pbool(p, &["bootstrap"]),
            agent: opt(&["agent"]),
        };
        let mut v = self.worktree_call(|rt| rt.create(request.clone()))?;
        if let Some(o) = v.as_object_mut() {
            o.entry("branch").or_insert_with(|| json!(request.branch));
            if !o.contains_key("bootstrap") {
                let report = o.remove("report").unwrap_or(Value::Null);
                o.insert("bootstrap".into(), report);
            }
        }
        Ok(v)
    }

    pub(super) fn worktree_open(&self, p: &Value) -> ApiResult {
        let path = req_str(p, &["path"])?.to_string();
        let label = pstr(p, &["label"])
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string);
        self.worktree_call(|rt| rt.open(&path, label.as_deref()))
    }

    pub(super) fn worktree_remove(&self, p: &Value) -> ApiResult {
        let path = req_str(p, &["path"])?.to_string();
        let force = pbool(p, &["force"]).unwrap_or(false);
        self.worktree_call(|rt| rt.remove(&path, force))
    }
}

/// snake_cases keys and expands internal `section_id` / `pane_id` into public entities.
fn shape(raw: Value, before: &Session, after: &Session) -> Value {
    match snake_keys(raw) {
        Value::Array(rows) => Value::Array(
            rows.into_iter()
                .map(|r| expand_ids(r, before, after))
                .collect(),
        ),
        other => expand_ids(other, before, after),
    }
}

fn expand_ids(v: Value, before: &Session, after: &Session) -> Value {
    let Value::Object(mut o) = v else {
        return v;
    };
    if let Some(Value::String(id)) = o.remove("section_id") {
        o.insert("section".into(), section_value(&id, before, after));
    }
    if let Some(Value::String(id)) = o.remove("pane_id") {
        o.insert("pane".into(), pane_value(&id, before, after));
    }
    Value::Object(o)
}

fn section_value(id: &str, before: &Session, after: &Session) -> Value {
    if let Some(w) = after.workspaces.iter().find(|w| w.id == id) {
        return ws_json(after, w, false);
    }
    let public = before
        .public_id_of_workspace(id)
        .unwrap_or_else(|| id.to_string());
    json!({"id": public, "uuid": id, "section": public})
}

fn pane_value(id: &str, before: &Session, after: &Session) -> Value {
    if let Some((w, t, p)) = locate_pane(after, id) {
        return pane_json(after, w, t, p);
    }
    let public = before
        .public_id_of_pane(id)
        .unwrap_or_else(|| id.to_string());
    json!({"id": public, "uuid": id, "pane": public})
}

fn snake_case(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    for (i, c) in key.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Recursively snake_cases object keys, leaving `env` maps (user variable names) untouched.
fn snake_keys(v: Value) -> Value {
    match v {
        Value::Object(o) => {
            let mut out = Map::with_capacity(o.len());
            for (k, val) in o {
                let key = snake_case(&k);
                let val = if key == "env" { val } else { snake_keys(val) };
                out.insert(key, val);
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.into_iter().map(snake_keys).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snake_keys_converts_camel_case_but_not_env() {
        let v = snake_keys(
            json!({"isMain": true, "sectionId": "x", "env": {"NODE_ENV": "a"},
            "linked": [{"pathKind": 1}]}),
        );
        assert_eq!(
            v,
            json!({"is_main": true, "section_id": "x", "env": {"NODE_ENV": "a"},
                "linked": [{"path_kind": 1}]})
        );
    }

    #[test]
    fn error_mapping_covers_every_variant() {
        let code = |e: WorktreeRuntimeError| worktree_api_error(e).code;
        let git = |e| WorktreeRuntimeError::Git(e);
        let dirty = worktree_api_error(git(WorktreeError::DirtyWorktree { dirty_count: 3 }));
        assert_eq!(dirty.code, ApiErrorCode::Conflict);
        assert_eq!(
            dirty.message,
            "worktree has 3 uncommitted changes; pass force"
        );
        assert_eq!(
            code(git(WorktreeError::MainWorktree)),
            ApiErrorCode::Conflict
        );
        assert_eq!(
            code(git(WorktreeError::DestinationExists)),
            ApiErrorCode::Conflict
        );
        assert_eq!(
            code(git(WorktreeError::InvalidBranch)),
            ApiErrorCode::InvalidParams
        );
        assert_eq!(
            code(git(WorktreeError::NotARepository)),
            ApiErrorCode::NotFound
        );
        assert_eq!(
            code(git(WorktreeError::GitNotFound)),
            ApiErrorCode::Unsupported
        );
        let failed = worktree_api_error(git(WorktreeError::GitFailed {
            args: vec!["worktree".into()],
            stderr: "  fatal: boom\r\n".into(),
        }));
        assert_eq!(failed.code, ApiErrorCode::Conflict);
        assert_eq!(failed.message, "fatal: boom");
    }
}
