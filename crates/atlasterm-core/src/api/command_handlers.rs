//! `session.commands`, `commands.search` and `commands.saved.*` handlers.

use serde_json::{json, Value};

use crate::api::router::{missing, pbool, pint, pstr, req_str, ApiResult, ApiRouter};
use crate::api::wire::ApiError;
use crate::registry::{unix_now_secs, SavedCommand, SavedCommandScope};

type PaneContext = (String, String, Option<String>);

fn strip_output(v: &mut Value) {
    if let Some(o) = v.as_object_mut() {
        o.remove("output");
    }
}

impl ApiRouter {
    /// Internal pane id, owning section id and agent kind for an optional `pane` param.
    fn pane_context(&self, p: &Value) -> Result<Option<PaneContext>, ApiError> {
        let Some(q) = pstr(p, &["pane"]) else {
            return Ok(None);
        };
        let s = self.session.snapshot();
        let pane = s
            .pane_by_public_id(q)
            .ok_or_else(|| ApiError::not_found(format!("Pane '{q}' not found")))?;
        let ws = s
            .workspace_for_pane(&pane.id)
            .map(|w| w.id.clone())
            .unwrap_or_default();
        Ok(Some((
            pane.id.clone(),
            ws,
            pane.agent.as_ref().map(|a| a.kind_id.clone()),
        )))
    }

    fn pane_session_id(&self, pane_id: &str) -> Option<String> {
        let reg = self.registry.as_ref()?;
        reg.shell_session_for_pane(pane_id)
            .or_else(|| reg.latest_shell_for_pane(pane_id).map(|r| r.id))
    }

    pub(super) fn session_commands(&self, p: &Value) -> ApiResult {
        let reg = self.registry()?;
        let session_id = if let Some(q) = pstr(p, &["session"]) {
            self.resolve_record(q)?.id
        } else {
            let s = self.session.snapshot();
            let pane = self.pane_id(&s, p)?;
            self.pane_session_id(&pane)
                .ok_or_else(|| ApiError::not_found("No session recorded for that pane"))?
        };
        let limit = pint(p, &["limit", "last"]).map_or(20, |n| n.max(1) as usize);
        let rows = reg.command_log().commands(
            &session_id,
            limit,
            pint(p, &["before"]),
            pstr(p, &["text", "grep"]),
        );
        let with_output = pbool(p, &["output"]).unwrap_or(false);
        let commands: Vec<Value> = rows
            .iter()
            .map(|r| {
                let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
                if !with_output {
                    strip_output(&mut v);
                }
                v
            })
            .collect();
        Ok(json!({"session": session_id, "commands": commands}))
    }

    pub(super) fn commands_search(&self, p: &Value) -> ApiResult {
        let reg = self.registry()?;
        let text = req_str(p, &["text", "query"])?;
        let limit = pint(p, &["limit"]).map_or(50, |n| n.max(1) as usize);
        let session = match pstr(p, &["session"]) {
            Some(q) => Some(self.resolve_record(q)?.id),
            None => None,
        };
        let with_output = pbool(p, &["output"]).unwrap_or(false);
        let commands: Vec<Value> = reg
            .command_log()
            .search_filtered(text, session.as_deref(), limit)
            .iter()
            .map(|r| {
                let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
                if !with_output {
                    strip_output(&mut v);
                }
                v
            })
            .collect();
        Ok(json!({"commands": commands}))
    }

    fn section_param(&self, q: &str) -> Result<String, ApiError> {
        let s = self.session.snapshot();
        s.workspace_by_public_id(q)
            .map(|w| w.id.clone())
            .ok_or_else(|| ApiError::not_found(format!("Section '{q}' not found")))
    }

    pub(super) fn saved_list(&self, p: &Value) -> ApiResult {
        let reg = self.registry()?;
        let ctx = self.pane_context(p)?;
        let session = match pstr(p, &["session"]) {
            Some(q) => Some(self.resolve_record(q)?.id),
            None => ctx
                .as_ref()
                .and_then(|(pane, _, _)| self.pane_session_id(pane)),
        };
        let section = match pstr(p, &["section"]) {
            Some(q) => Some(self.section_param(q)?),
            None => ctx.as_ref().map(|(_, ws, _)| ws.clone()),
        };
        let kind = ctx.as_ref().and_then(|(_, _, k)| k.clone());
        let all = reg
            .saved_commands()
            .list(session.as_deref(), section.as_deref(), kind.as_deref());
        let pick = |scope: SavedCommandScope| -> Vec<Value> {
            all.iter()
                .filter(|c| c.scope == scope)
                .map(|c| serde_json::to_value(c).unwrap_or(Value::Null))
                .collect()
        };
        Ok(json!({
            "session": pick(SavedCommandScope::Session),
            "section": pick(SavedCommandScope::Section),
            "all": pick(SavedCommandScope::All),
        }))
    }

    pub(super) fn saved_save(&self, p: &Value) -> ApiResult {
        let reg = self.registry()?;
        let name = req_str(p, &["name"])?.trim().to_string();
        let text = req_str(p, &["text", "command"])?.to_string();
        let scope = match pstr(p, &["scope"]).map(str::to_ascii_lowercase).as_deref() {
            None | Some("all") => SavedCommandScope::All,
            Some("session") => SavedCommandScope::Session,
            Some("section") => SavedCommandScope::Section,
            Some(o) => {
                return Err(ApiError::invalid_params(format!(
                    "Invalid scope '{o}': use session, section or all"
                )))
            }
        };
        let ctx = self.pane_context(p)?;
        let owner = match scope {
            SavedCommandScope::All => None,
            SavedCommandScope::Session => Some(match pstr(p, &["owner", "session"]) {
                Some(q) => self.resolve_record(q)?.id,
                None => ctx
                    .as_ref()
                    .and_then(|(pane, _, _)| self.pane_session_id(pane))
                    .ok_or_else(|| missing("owner"))?,
            }),
            SavedCommandScope::Section => Some(match pstr(p, &["owner", "section"]) {
                Some(q) => self.section_param(q)?,
                None => ctx
                    .as_ref()
                    .map(|(_, ws, _)| ws.clone())
                    .ok_or_else(|| missing("owner"))?,
            }),
        };
        let now = unix_now_secs();
        let saved = reg.saved_commands().save(SavedCommand {
            id: uuid::Uuid::new_v4().to_string(),
            scope,
            owner,
            name,
            text,
            sort: 0,
            created_at: now,
            updated_at: now,
            source_command_id: None,
        });
        Ok(serde_json::to_value(saved).unwrap_or(Value::Null))
    }

    pub(super) fn saved_delete(&self, p: &Value) -> ApiResult {
        let reg = self.registry()?;
        let id = req_str(p, &["id"])?;
        if !reg.saved_commands().delete(id) {
            return Err(ApiError::not_found(format!(
                "Saved command '{id}' not found"
            )));
        }
        Ok(json!({"id": id, "deleted": true}))
    }

    pub(super) fn saved_run(&self, p: &Value) -> ApiResult {
        let reg = self.registry()?;
        let id = req_str(p, &["id"])?;
        let cmd = reg
            .saved_commands()
            .get(id)
            .ok_or_else(|| ApiError::not_found(format!("Saved command '{id}' not found")))?;
        let s = self.session.snapshot();
        let pane = self.pane_id(&s, p)?;
        let enter = pbool(p, &["enter"]).unwrap_or(true);
        let text = if enter {
            format!("{}\r", cmd.text)
        } else {
            cmd.text.clone()
        };
        self.send(&s, &pane, &text)
    }
}
