//! `history.*` handlers over `SessionRegistry`.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::api::router::{missing, pbool, pint, pstr, req_str, ApiResult, ApiRouter};
use crate::api::wire::{ApiError, ApiErrorCode};
use crate::registry::{
    unix_now_secs, RegistryLookupError, SessionQuery, SessionRecord, SessionRegistry,
};

impl ApiRouter {
    pub(super) fn registry(&self) -> Result<&Arc<SessionRegistry>, ApiError> {
        self.registry.as_ref().ok_or_else(|| {
            ApiError::new(
                ApiErrorCode::Unsupported,
                "session registry is not available",
            )
        })
    }

    /// Resolves a full id or unique prefix to a history record.
    pub(super) fn resolve_record(&self, q: &str) -> Result<SessionRecord, ApiError> {
        match self.registry()?.resolve_id_prefix(q) {
            Ok(r) => Ok(r),
            Err(RegistryLookupError::NotFound) => {
                Err(ApiError::not_found(format!("Session '{q}' not found")))
            }
            Err(RegistryLookupError::Ambiguous(ids)) => Err(ApiError::new(
                ApiErrorCode::Conflict,
                format!("Session id '{q}' is ambiguous: {}", ids.join(", ")),
            )),
        }
    }

    pub(super) fn history_list(&self, p: &Value) -> ApiResult {
        let reg = self.registry()?;
        let mut kinds: BTreeSet<String> = BTreeSet::new();
        if let Some(a) = p.get("agents").and_then(Value::as_array) {
            kinds.extend(a.iter().filter_map(|v| v.as_str().map(str::to_string)));
        }
        if let Some(k) = pstr(p, &["agent"]) {
            kinds.insert(k.to_string());
        }
        let query = SessionQuery {
            kinds: (!kinds.is_empty()).then_some(kinds),
            workspace_root: pstr(p, &["workspace", "workspace_root"]).map(str::to_string),
            since: p.get("since").and_then(Value::as_f64),
            text: pstr(p, &["text"]).map(str::to_string),
            only_open: pbool(p, &["only_open"]).unwrap_or(false),
            only_resumable: pbool(p, &["only_resumable"]).unwrap_or(false),
            limit: pint(p, &["limit"]).map(|n| n.max(0) as usize),
            offset: pint(p, &["offset"]).map(|n| n.max(0) as usize),
        };
        let sessions: Vec<Value> = reg
            .list(&query)
            .iter()
            .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
            .collect();
        Ok(json!({"sessions": sessions}))
    }

    pub(super) fn history_get(&self, p: &Value) -> ApiResult {
        let rec = self.resolve_record(req_str(p, &["id", "session"])?)?;
        Ok(serde_json::to_value(rec).unwrap_or(Value::Null))
    }

    pub(super) fn history_rename(&self, p: &Value) -> ApiResult {
        let rec = self.resolve_record(req_str(p, &["id", "session"])?)?;
        let title = req_str(p, &["title"])?;
        let updated = self
            .registry()?
            .rename(&rec.id, title)
            .ok_or_else(|| ApiError::not_found(format!("Session '{}' not found", rec.id)))?;
        Ok(serde_json::to_value(updated).unwrap_or(Value::Null))
    }

    pub(super) fn history_forget(&self, p: &Value) -> ApiResult {
        let rec = self.resolve_record(req_str(p, &["id", "session"])?)?;
        let forgotten = self.registry()?.forget(&rec.id);
        Ok(json!({"id": rec.id, "forgotten": forgotten}))
    }

    pub(super) fn history_prune(&self, p: &Value) -> ApiResult {
        let reg = self.registry()?;
        let cutoff = if let Some(b) = p.get("before").and_then(Value::as_f64) {
            b
        } else if let Some(d) = p.get("older_than_days").and_then(Value::as_f64) {
            unix_now_secs() - d * 86_400.0
        } else {
            return Err(missing("before"));
        };
        Ok(json!({"pruned": reg.prune_sessions_older_than(cutoff)}))
    }

    pub(super) fn history_resume(&self, p: &Value) -> ApiResult {
        let rec = self.resolve_record(req_str(p, &["id", "session"])?)?;
        self.resumer.resume(&rec.id, p)
    }
}
