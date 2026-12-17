//! Trait-injected JSON-RPC router. Every handler runs against `SessionAccess`, `PaneRuntime`
//! and friends so it is unit-testable with in-memory fakes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};

use crate::agents::{
    bundled_manifests, build_launch_command, build_resume_command, split_command_tokens,
    AgentManifest, AgentObservation, AgentState, ShellQuotingStyle, StopSignal,
};
use crate::api::events::ApiEventHub;
use crate::api::key_encoder::encode_key;
use crate::api::report_precedence::{detection_may_override, Clock};
use crate::api::runtime::{
    MutateFn, Notifier, PaneRuntime, ReadSource, RouterDeps, SessionAccess, SessionResumer,
    Sleeper, WorktreeRuntime,
};
use crate::api::session_events::diff_session_events;
use crate::api::wire::{ApiError, ApiErrorCode, ApiRequest, ApiResponse, ConnId};
use crate::git::path_leaf_name;
use crate::registry::SessionRegistry;
use crate::session::split_node::{Axis, Direction, GridOrientation};
use crate::session::{MutationOutcome, Pane, PaneShellSpec, Session, SessionModel, Tab, Workspace};

pub type ApiResult = Result<Value, ApiError>;

/// What the transport should do after the router handled a request.
#[derive(Debug, Clone, PartialEq)]
pub enum ApiOutcome {
    Response(ApiResponse),
    /// `events.subscribe` succeeded: write this response, then stream hub events.
    Subscribed(ApiResponse),
}

impl ApiOutcome {
    pub fn response(&self) -> &ApiResponse {
        match self {
            Self::Response(r) | Self::Subscribed(r) => r,
        }
    }
}

pub const METHODS: &[&str] = &[
    "server.ping",
    "server.version",
    "server.schema",
    "session.snapshot",
    "section.create",
    "section.list",
    "section.get",
    "section.rename",
    "section.set_default_folder",
    "section.remove",
    "section.focus",
    "workspace.create",
    "workspace.list",
    "workspace.get",
    "workspace.focus",
    "workspace.rename",
    "workspace.close",
    "workspace.reconcile",
    "tab.create",
    "tab.list",
    "tab.get",
    "tab.focus",
    "tab.rename",
    "tab.close",
    "tab.move",
    "tab.grid",
    "tab.zoom_out",
    "tab.layout",
    "tab.fill_slot",
    "tab.clear_slot",
    "pane.split",
    "pane.list",
    "pane.get",
    "pane.focus",
    "pane.rename",
    "pane.close",
    "pane.zoom",
    "pane.neighbor",
    "pane.send_text",
    "pane.send_keys",
    "pane.run",
    "pane.read",
    "pane.wait_for_output",
    "pane.process_info",
    "pane.processes",
    "pane.signal",
    "pane.report_agent",
    "pane.report_agent_session",
    "pane.report_metadata",
    "agent.list",
    "agent.get",
    "agent.read",
    "agent.explain",
    "agent.prompt",
    "agent.wait",
    "agent.send_keys",
    "agent.focus",
    "agent.start",
    "agent.rename",
    "history.list",
    "history.get",
    "history.rename",
    "history.forget",
    "history.prune",
    "history.resume",
    "session.commands",
    "commands.search",
    "commands.saved.list",
    "commands.saved.save",
    "commands.saved.delete",
    "commands.saved.run",
    "notification.show",
    "events.subscribe",
    "worktree.list",
    "worktree.create",
    "worktree.open",
    "worktree.remove",
];

const PTY_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(100);
const DEFAULT_WAIT_MS: u64 = 30_000;
const MAX_WAIT_MS: u64 = 86_400_000;

struct ReportEntry {
    last: Duration,
    cadence: Option<Duration>,
}

pub struct ApiRouter {
    pub(super) session: Arc<dyn SessionAccess>,
    pub(super) panes: Arc<dyn PaneRuntime>,
    notifier: Arc<dyn Notifier>,
    clock: Arc<dyn Clock>,
    pub(super) sleeper: Arc<dyn Sleeper>,
    pub(super) resumer: Arc<dyn SessionResumer>,
    pub(super) registry: Option<Arc<SessionRegistry>>,
    hub: Arc<ApiEventHub>,
    reports: Mutex<HashMap<String, ReportEntry>>,
    pub(super) worktrees: Option<Arc<dyn WorktreeRuntime>>,
}

// ---------------------------------------------------------------------------
// Param helpers
// ---------------------------------------------------------------------------

pub(super) fn pstr<'a>(p: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| p.get(*k).and_then(Value::as_str))
}

pub(super) fn pint(p: &Value, keys: &[&str]) -> Option<i64> {
    keys.iter().find_map(|k| p.get(*k).and_then(Value::as_i64))
}

pub(super) fn pbool(p: &Value, keys: &[&str]) -> Option<bool> {
    keys.iter().find_map(|k| p.get(*k).and_then(Value::as_bool))
}

pub(super) fn missing(name: &str) -> ApiError {
    ApiError::invalid_params(format!("Missing required '{name}' parameter"))
}

pub(super) fn req_str<'a>(p: &'a Value, keys: &[&str]) -> Result<&'a str, ApiError> {
    pstr(p, keys)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| missing(keys[0]))
}

fn timeout_param(p: &Value) -> Duration {
    let ms = pint(p, &["timeout_ms"])
        .map(|v| v.max(0) as u64)
        .unwrap_or(DEFAULT_WAIT_MS)
        .min(MAX_WAIT_MS);
    Duration::from_millis(ms)
}

fn pub_pane(s: &Session, id: &str) -> String {
    s.public_id_of_pane(id).unwrap_or_else(|| id.to_string())
}

pub(super) fn locate_pane<'a>(
    s: &'a Session,
    id: &str,
) -> Option<(&'a Workspace, &'a Tab, &'a Pane)> {
    s.workspaces.iter().find_map(|w| {
        w.tabs
            .iter()
            .find_map(|t| t.layout.find_pane(id).map(|p| (w, t, p)))
    })
}

fn locate_tab<'a>(s: &'a Session, id: &str) -> Option<(&'a Workspace, &'a Tab)> {
    s.workspaces
        .iter()
        .find_map(|w| w.tabs.iter().find(|t| t.id == id).map(|t| (w, t)))
}

// ---------------------------------------------------------------------------
// Entity JSON
// ---------------------------------------------------------------------------

fn agent_json(s: &Session, p: &Pane) -> Option<Value> {
    let a = p.agent.as_ref()?;
    let pid = pub_pane(s, &p.id);
    Some(json!({
        "pane": pid,
        "id": pid,
        "uuid": p.id,
        "kind": a.kind_id,
        "name": a.display_name,
        "state": a.state,
        "reason": a.reason,
        "pid": a.pid,
        "label": p.custom_title,
    }))
}

pub(super) fn pane_json(s: &Session, w: &Workspace, t: &Tab, p: &Pane) -> Value {
    let id = pub_pane(s, &p.id);
    json!({
        "id": id,
        "uuid": p.id,
        "pane": id,
        "tab": s.public_id_of_tab(&t.id),
        "section": s.public_id_of_workspace(&w.id),
        "title": p.display_title(),
        "cwd": p.cwd,
        "shell": p.shell,
        "agent": agent_json(s, p),
        "focused": t.focused_pane_id.as_deref() == Some(p.id.as_str()),
        "zoomed": t.zoomed_pane_id.as_deref() == Some(p.id.as_str()),
    })
}

fn tab_json(s: &Session, w: &Workspace, t: &Tab) -> Value {
    let id = s.public_id_of_tab(&t.id);
    json!({
        "id": id,
        "uuid": t.id,
        "tab": id,
        "section": s.public_id_of_workspace(&w.id),
        "title": t.display_title(),
        "panes": t.layout.panes().iter().map(|p| pub_pane(s, &p.id)).collect::<Vec<_>>(),
        "focused_pane": t.focused_pane_id.as_deref().map(|p| pub_pane(s, p)),
        "zoomed_pane": t.zoomed_pane_id.as_deref().map(|p| pub_pane(s, p)),
        "grid_shape": t.grid_shape,
        "is_grid": t.is_grid,
        "empty_slots": t.layout.empty_slots(),
        "selected": w.selected_tab_id.as_deref() == Some(t.id.as_str()),
    })
}

pub(super) fn ws_json(s: &Session, w: &Workspace, detail: bool) -> Value {
    let id = s.public_id_of_workspace(&w.id);
    let mut v = json!({
        "id": id,
        "uuid": w.id,
        "section": id,
        "workspace": id,
        "name": w.name,
        "cwd": w.root,
        "default_folder": w.root,
        "branch": w.branch,
        "is_worktree": w.is_worktree,
        "focused": s.focused_workspace_id.as_deref() == Some(w.id.as_str()),
    });
    let o = v.as_object_mut().expect("object");
    if detail {
        o.insert(
            "tabs".into(),
            Value::Array(w.tabs.iter().map(|t| tab_json(s, w, t)).collect()),
        );
    } else {
        o.insert("tabs_count".into(), json!(w.tabs.len()));
    }
    v
}

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

impl ApiRouter {
    pub fn new(deps: RouterDeps) -> Self {
        Self {
            session: deps.session,
            panes: deps.panes,
            notifier: deps.notifier,
            clock: deps.clock,
            sleeper: deps.sleeper,
            resumer: deps.resumer,
            registry: deps.registry,
            hub: deps.hub,
            reports: Mutex::new(HashMap::new()),
            worktrees: None,
        }
    }

    /// Enables `worktree.*`; without a runtime those methods return `unsupported`.
    pub fn with_worktrees(mut self, runtime: Arc<dyn WorktreeRuntime>) -> Self {
        self.worktrees = Some(runtime);
        self
    }

    pub fn hub(&self) -> &Arc<ApiEventHub> {
        &self.hub
    }

    /// True while a directly reported agent state still wins over screen detection.
    pub fn detection_allowed(&self, internal_pane_id: &str) -> bool {
        let reports = self.reports.lock().unwrap_or_else(|e| e.into_inner());
        match reports.get(internal_pane_id) {
            None => true,
            Some(r) => detection_may_override(Some(r.last), r.cadence, self.clock.as_ref()),
        }
    }

    pub fn handle(&self, request: ApiRequest, conn_id: ConnId) -> ApiOutcome {
        let id = request.id.clone();
        let method = request.method.replace('-', "_");
        match self.dispatch(&method, &request.params, conn_id) {
            Ok(v) if method == "events.subscribe" => {
                ApiOutcome::Subscribed(ApiResponse::success(id, v))
            }
            Ok(v) => ApiOutcome::Response(ApiResponse::success(id, v)),
            Err(e) => ApiOutcome::Response(ApiResponse::failure(Some(id), e)),
        }
    }

    fn dispatch(&self, method: &str, p: &Value, conn: ConnId) -> ApiResult {
        match method {
            "server.ping" => Ok(json!({})),
            "server.version" => Ok(json!({"version": crate::VERSION, "protocol": 1})),
            "server.schema" => Ok(json!({"methods": METHODS})),
            "session.snapshot" => Ok(self.session_snapshot()),

            "section.create" => self.section_create(p),
            "workspace.create" => self.workspace_create(p),
            "section.list" | "workspace.list" => {
                let s = self.session.snapshot();
                Ok(Value::Array(
                    s.workspaces.iter().map(|w| ws_json(&s, w, false)).collect(),
                ))
            }
            "section.get" | "workspace.get" => {
                let s = self.session.snapshot();
                let w = self.ws_or_focused(&s, p)?;
                Ok(ws_json(&s, w, true))
            }
            "section.rename" | "workspace.rename" => self.section_rename(p),
            "section.set_default_folder" => self.section_set_folder(p),
            "section.remove" | "workspace.close" => self.section_remove(p),
            "section.focus" | "workspace.focus" => self.section_focus(p),
            "workspace.reconcile" => Ok(json!({"moves": []})),

            "tab.create" => self.tab_create(p),
            "tab.list" => self.tab_list(p),
            "tab.get" => {
                let s = self.session.snapshot();
                let (w, t) = self.tab_or_selected(&s, p)?;
                Ok(tab_json(&s, w, t))
            }
            "tab.focus" => self.tab_focus(p),
            "tab.rename" => self.tab_rename(p),
            "tab.close" => self.tab_close(p),
            "tab.move" => self.tab_move(p),
            "tab.grid" => self.tab_grid(p),
            "tab.zoom_out" => self.tab_zoom_out(p),
            "tab.layout" => self.tab_layout(p),
            "tab.fill_slot" => self.tab_fill_slot(p),
            "tab.clear_slot" => self.tab_clear_slot(p),

            "pane.split" => self.pane_split(p),
            "pane.list" => self.pane_list(p),
            "pane.get" => {
                let s = self.session.snapshot();
                let id = self.pane_id(&s, p)?;
                let (w, t, pane) = locate_pane(&s, &id).ok_or_else(|| not_found_pane(&id))?;
                let mut v = pane_json(&s, w, t, pane);
                v["pid"] = json!(self.panes.shell_pid(&id));
                Ok(v)
            }
            "pane.focus" => self.pane_focus(p),
            "pane.rename" => self.pane_rename(p),
            "pane.close" => self.pane_close(p),
            "pane.zoom" => self.pane_zoom(p),
            "pane.neighbor" => self.pane_neighbor(p),
            "pane.send_text" => {
                let s = self.session.snapshot();
                let id = self.pane_id(&s, p)?;
                let text = pstr(p, &["text"]).ok_or_else(|| missing("text"))?;
                self.send(&s, &id, text)
            }
            "pane.run" => {
                let s = self.session.snapshot();
                let id = self.pane_id(&s, p)?;
                let cmd = pstr(p, &["command", "text"]).ok_or_else(|| missing("command"))?;
                self.send(&s, &id, &format!("{cmd}\r"))
            }
            "pane.send_keys" => {
                let s = self.session.snapshot();
                let id = self.pane_id(&s, p)?;
                self.send_keys(&s, &id, p)
            }
            "pane.read" => {
                let s = self.session.snapshot();
                let id = self.pane_id(&s, p)?;
                self.read(&s, &id, p)
            }
            "pane.wait_for_output" => self.wait_for_output(p),
            "pane.process_info" => self.process_info(p),
            "pane.processes" => self.processes(p),
            "pane.signal" => self.signal(p),
            "pane.report_agent" => self.report_agent(p),
            "pane.report_agent_session" => self.report_agent_session(p),
            "pane.report_metadata" => self.report_metadata(p),

            "agent.list" => {
                let s = self.session.snapshot();
                Ok(Value::Array(
                    s.workspaces
                        .iter()
                        .flat_map(|w| &w.tabs)
                        .flat_map(|t| t.layout.panes())
                        .filter_map(|pane| agent_json(&s, pane))
                        .collect(),
                ))
            }
            "agent.get" => {
                let s = self.session.snapshot();
                let id = self.agent_pane_id(&s, p)?;
                let (_, _, pane) = locate_pane(&s, &id).ok_or_else(|| not_found_pane(&id))?;
                agent_json(&s, pane).ok_or_else(|| ApiError::not_found("no agent in pane"))
            }
            "agent.read" => {
                let s = self.session.snapshot();
                let id = self.agent_pane_id(&s, p)?;
                self.read(&s, &id, p)
            }
            "agent.explain" => {
                let s = self.session.snapshot();
                let id = self.agent_pane_id(&s, p)?;
                let ex = self
                    .panes
                    .explain(&id)
                    .ok_or_else(|| ApiError::not_found("no agent explanation available"))?;
                let mut v = serde_json::to_value(ex).unwrap_or_else(|_| json!({}));
                v["pane"] = json!(pub_pane(&s, &id));
                Ok(v)
            }
            "agent.send_keys" => {
                let s = self.session.snapshot();
                let id = self.agent_pane_id(&s, p)?;
                self.send_keys(&s, &id, p)
            }
            "agent.prompt" => self.agent_prompt(p),
            "agent.wait" => self.agent_wait(p),
            "agent.focus" => {
                let s = self.session.snapshot();
                let id = self.agent_pane_id(&s, p)?;
                self.focus_pane_id(&id)
            }
            "agent.start" => self.agent_start(p),
            "agent.rename" => self.agent_rename(p),

            "history.list" => self.history_list(p),
            "history.get" => self.history_get(p),
            "history.rename" => self.history_rename(p),
            "history.forget" => self.history_forget(p),
            "history.prune" => self.history_prune(p),
            "history.resume" => self.history_resume(p),
            "session.commands" => self.session_commands(p),
            "commands.search" => self.commands_search(p),
            "commands.saved.list" => self.saved_list(p),
            "commands.saved.save" | "commands.saved.add" => self.saved_save(p),
            "commands.saved.delete" => self.saved_delete(p),
            "commands.saved.run" => self.saved_run(p),

            "notification.show" => self.notification_show(p),
            "events.subscribe" => {
                let filters = p
                    .get("filters")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                self.hub.subscribe(conn, filters);
                Ok(json!({"subscribed": true}))
            }

            "worktree.list" if self.worktrees.is_some() => self.worktree_list(p),
            "worktree.create" if self.worktrees.is_some() => self.worktree_create(p),
            "worktree.open" if self.worktrees.is_some() => self.worktree_open(p),
            "worktree.remove" if self.worktrees.is_some() => self.worktree_remove(p),
            m if m.starts_with("worktree.") => Err(ApiError::new(
                ApiErrorCode::Unsupported,
                "worktrees arrive with spec 06",
            )),
            m => Err(ApiError::new(
                ApiErrorCode::Unsupported,
                format!("Unknown method '{m}'"),
            )),
        }
    }

    // -----------------------------------------------------------------------
    // Mutation + resolution plumbing
    // -----------------------------------------------------------------------

    /// Runs `f` through `SessionAccess::mutate`, publishes the session diff, returns the new session.
    fn mutate<T>(
        &self,
        f: impl FnOnce(&mut SessionModel) -> (MutationOutcome, T),
    ) -> Result<(Session, T), ApiError> {
        let before = self.session.snapshot();
        let mut slot: Option<T> = None;
        let boxed: MutateFn<'_> = Box::new(|m| {
            let (outcome, t) = f(m);
            slot = Some(t);
            outcome
        });
        let after = self.session.mutate(boxed);
        for ev in diff_session_events(&before, &after) {
            self.hub.publish(ev);
        }
        let t = slot.ok_or_else(|| ApiError::not_found("mutation was not applied"))?;
        Ok((after, t))
    }

    fn mutate_flag(&self, f: impl FnOnce(&mut SessionModel) -> bool) -> Result<Session, ApiError> {
        self.mutate(|m| {
            let changed = f(m);
            (
                MutationOutcome {
                    changed,
                    ..MutationOutcome::default()
                },
                changed,
            )
        })
        .map(|(s, _)| s)
    }

    fn ws_opt<'a>(
        &self,
        s: &'a Session,
        p: &Value,
        keys: &[&str],
    ) -> Result<Option<&'a Workspace>, ApiError> {
        match pstr(p, keys) {
            None => Ok(None),
            Some(v) => s
                .workspace_by_public_id(v)
                .map(Some)
                .ok_or_else(|| ApiError::not_found(format!("Section '{v}' not found"))),
        }
    }

    fn ws_required<'a>(&self, s: &'a Session, p: &Value) -> Result<&'a Workspace, ApiError> {
        self.ws_opt(s, p, &["section", "workspace", "id"])?
            .ok_or_else(|| missing("section"))
    }

    fn ws_or_focused<'a>(&self, s: &'a Session, p: &Value) -> Result<&'a Workspace, ApiError> {
        if let Some(w) = self.ws_opt(s, p, &["section", "workspace", "id"])? {
            return Ok(w);
        }
        s.focused_workspace_id
            .as_deref()
            .and_then(|id| s.workspaces.iter().find(|w| w.id == id))
            .or_else(|| s.workspaces.first())
            .ok_or_else(|| ApiError::not_found("No focused section found"))
    }

    fn tab_or_selected<'a>(
        &self,
        s: &'a Session,
        p: &Value,
    ) -> Result<(&'a Workspace, &'a Tab), ApiError> {
        if let Some(v) = pstr(p, &["tab"]) {
            let t = s
                .tab_by_public_id(v)
                .ok_or_else(|| ApiError::not_found(format!("Tab '{v}' not found")))?;
            return locate_tab(s, &t.id).ok_or_else(|| ApiError::not_found("Tab not found"));
        }
        let w = self.ws_or_focused(s, p)?;
        w.selected_tab_id
            .as_deref()
            .and_then(|id| w.tabs.iter().find(|t| t.id == id))
            .or_else(|| w.tabs.first())
            .map(|t| (w, t))
            .ok_or_else(|| ApiError::not_found("No selected tab in section"))
    }

    pub(super) fn pane_id(&self, s: &Session, p: &Value) -> Result<String, ApiError> {
        if let Some(v) = pstr(p, &["pane"]) {
            return match s.pane_by_public_id(v) {
                Some(x) => Ok(x.id.clone()),
                None if crate::api::PublicId::parse(v).is_err()
                    && uuid::Uuid::parse_str(v).is_err() =>
                {
                    Err(ApiError::invalid_params(format!("Invalid pane id '{v}'")))
                }
                None => Err(not_found_pane(v)),
            };
        }
        let w = self.ws_or_focused(s, &json!({}))?;
        let t = w
            .selected_tab_id
            .as_deref()
            .and_then(|id| w.tabs.iter().find(|t| t.id == id))
            .or_else(|| w.tabs.first());
        t.and_then(|t| {
            t.focused_pane_id
                .clone()
                .or_else(|| t.layout.first_pane().map(|p| p.id.clone()))
        })
        .ok_or_else(|| ApiError::not_found("No focused pane found"))
    }

    fn agent_pane_id(&self, s: &Session, p: &Value) -> Result<String, ApiError> {
        let q = req_str(p, &["agent"])?;
        if let Some(pane) = s.pane_by_public_id(q) {
            if pane.agent.is_some() {
                return Ok(pane.id.clone());
            }
        }
        let matches: Vec<&Pane> = s
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .flat_map(|t| t.layout.panes())
            .filter(|pane| {
                pane.agent
                    .as_ref()
                    .is_some_and(|a| a.kind_id.eq_ignore_ascii_case(q))
                    || pane.custom_title.as_deref() == Some(q)
            })
            .collect();
        match matches.len() {
            0 => Err(ApiError::not_found(format!("No agent found matching '{q}'"))),
            1 => Ok(matches[0].id.clone()),
            _ => Err(ApiError::new(
                ApiErrorCode::Conflict,
                format!(
                    "Multiple agents matched '{q}': {}",
                    matches
                        .iter()
                        .map(|m| pub_pane(s, &m.id))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )),
        }
    }

    // -----------------------------------------------------------------------
    // Session / sections
    // -----------------------------------------------------------------------

    fn session_snapshot(&self) -> Value {
        let s = self.session.snapshot();
        json!({
            "default_folder": s.default_folder,
            "focused": s.focused_workspace_id.as_deref().and_then(|id| s.public_id_of_workspace(id)),
            "workspaces": s.workspaces.iter().map(|w| ws_json(&s, w, true)).collect::<Vec<_>>(),
        })
    }

    fn section_create(&self, p: &Value) -> ApiResult {
        let name = req_str(p, &["name"])?.trim().to_string();
        let folder = pstr(p, &["default_folder", "cwd"]).map(str::to_string);
        self.create_section(&name, folder.as_deref())
    }

    fn workspace_create(&self, p: &Value) -> ApiResult {
        let cwd = req_str(p, &["cwd", "root"])?.to_string();
        let name = pstr(p, &["label", "name"])
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| path_leaf_name(&cwd));
        self.create_section(&name, Some(&cwd))
    }

    fn create_section(&self, name: &str, folder: Option<&str>) -> ApiResult {
        let (s, id) = self.mutate(|m| {
            let o = m.create_section(name, folder);
            let id = o.created_id.clone();
            (o, id)
        })?;
        let id = id.ok_or_else(|| ApiError::invalid_params("Section name must not be empty"))?;
        let w = s
            .workspaces
            .iter()
            .find(|w| w.id == id)
            .ok_or_else(|| ApiError::not_found("Section not found"))?;
        Ok(ws_json(&s, w, true))
    }

    fn section_rename(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let target = self.ws_required(&s, p)?;
        let name = req_str(p, &["name", "label"])?.trim().to_string();
        if s
            .workspaces
            .iter()
            .any(|w| w.id != target.id && w.name.eq_ignore_ascii_case(&name))
        {
            return Err(ApiError::new(
                ApiErrorCode::Conflict,
                format!("A section named '{name}' already exists"),
            ));
        }
        let tid = target.id.clone();
        let after = self.mutate_flag(|m| m.rename_section(&tid, &name))?;
        ws_after(&after, &tid)
    }

    fn section_set_folder(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let target = self.ws_required(&s, p)?;
        let folder = req_str(p, &["default_folder", "folder", "path"])?.to_string();
        let tid = target.id.clone();
        let after = self.mutate_flag(|m| m.set_section_default_folder(&tid, &folder))?;
        ws_after(&after, &tid)
    }

    fn section_remove(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let target = self.ws_required(&s, p)?;
        let dest = self.ws_opt(&s, p, &["move_to", "move_tabs_to"])?;
        if dest.is_some_and(|d| d.id == target.id) {
            return Err(ApiError::invalid_params(
                "Cannot move a section's sessions into itself",
            ));
        }
        if s.workspaces.len() <= 1 {
            return Err(ApiError::new(
                ApiErrorCode::Conflict,
                "Can't remove the only section",
            ));
        }
        let pubid = s.public_id_of_workspace(&target.id);
        let (tid, tab_count) = (target.id.clone(), target.tabs.len());
        let dest_id = dest.map(|d| d.id.clone());
        let (after, _) = self.mutate(|m| {
            let o = m.remove_section(&tid, dest_id.as_deref());
            (o, ())
        })?;
        let mut out = json!({"section": pubid, "id": pubid, "uuid": tid});
        match dest_id {
            Some(d) => out["move_to"] = json!(after.public_id_of_workspace(&d)),
            None => out["closed_tabs"] = json!(tab_count),
        }
        Ok(out)
    }

    fn section_focus(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let target = self.ws_required(&s, p)?;
        let tid = target.id.clone();
        self.mutate_flag(|m| m.focus_section(&tid))?;
        let pubid = s.public_id_of_workspace(&tid);
        Ok(json!({"section": pubid, "id": pubid, "uuid": tid}))
    }

    // -----------------------------------------------------------------------
    // Tabs
    // -----------------------------------------------------------------------

    fn tab_create(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let ws = self.ws_or_focused(&s, p)?;
        let ws_id = ws.id.clone();
        let cwd = pstr(p, &["cwd"]).map(str::to_string);
        let title = pstr(p, &["label", "title"]).map(str::to_string);
        let (after, ids) = self.mutate(|m| {
            let o = m.add_tab(Some(&ws_id), cwd.as_deref(), PaneShellSpec::default());
            if let (Some(t), Some(tab_id)) = (&title, &o.created_id) {
                m.rename_tab(tab_id, Some(t));
            }
            let ids = (o.created_id.clone(), o.secondary_id.clone());
            (o, ids)
        })?;
        let tab_id = ids.0.ok_or_else(|| ApiError::not_found("Failed to create tab"))?;
        let (w, t) = locate_tab(&after, &tab_id).ok_or_else(|| ApiError::not_found("Tab"))?;
        let mut v = tab_json(&after, w, t);
        v["pane"] = json!(ids.1.map(|p| pub_pane(&after, &p)));
        Ok(v)
    }

    fn tab_list(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let filter = self.ws_opt(&s, p, &["section", "workspace"])?;
        Ok(Value::Array(
            s.workspaces
                .iter()
                .filter(|w| filter.is_none_or(|f| f.id == w.id))
                .flat_map(|w| w.tabs.iter().map(|t| tab_json(&s, w, t)).collect::<Vec<_>>())
                .collect(),
        ))
    }

    fn tab_focus(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let (_, t) = self.tab_or_selected(&s, p)?;
        let tid = t.id.clone();
        let after = self.mutate_flag(|m| m.select_tab(&tid))?;
        tab_after(&after, &tid)
    }

    fn tab_rename(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let (_, t) = self.tab_or_selected(&s, p)?;
        let tid = t.id.clone();
        let title = pstr(p, &["title", "name"]).map(str::to_string);
        let after = self.mutate_flag(|m| m.rename_tab(&tid, title.as_deref()))?;
        tab_after(&after, &tid)
    }

    fn tab_close(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let (_, t) = self.tab_or_selected(&s, p)?;
        let tid = t.id.clone();
        let pubid = s.public_id_of_tab(&tid);
        self.mutate(|m| (m.close_tab(&tid), ()))?;
        Ok(json!({"tab": pubid, "id": pubid, "uuid": tid}))
    }

    fn tab_move(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let tab = req_str(p, &["tab"])?;
        let t = s
            .tab_by_public_id(tab)
            .ok_or_else(|| ApiError::not_found(format!("Tab '{tab}' not found")))?;
        let dest = self
            .ws_opt(&s, p, &["section", "to", "move_to"])?
            .ok_or_else(|| missing("section"))?;
        let (tid, did) = (t.id.clone(), dest.id.clone());
        let after = self.mutate_flag(|m| m.move_tab(&tid, &did))?;
        let (w, nt) = locate_tab(&after, &tid).ok_or_else(|| ApiError::not_found("Tab"))?;
        let mut v = tab_json(&after, w, nt);
        v["old_id"] = json!(s.public_id_of_tab(&tid));
        Ok(v)
    }

    fn tab_grid(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let arr = p
            .get("panes")
            .and_then(Value::as_array)
            .ok_or_else(|| missing("panes"))?;
        let mut ids = Vec::new();
        for v in arr {
            let q = v.as_str().ok_or_else(|| ApiError::invalid_params("panes must be strings"))?;
            ids.push(
                s.pane_by_public_id(q)
                    .map(|x| x.id.clone())
                    .ok_or_else(|| not_found_pane(q))?,
            );
        }
        let (after, tab) = self.mutate(|m| {
            let tab = m.arrange_grid(&ids);
            (
                MutationOutcome {
                    changed: tab.is_some(),
                    ..MutationOutcome::default()
                },
                tab,
            )
        })?;
        let tab = tab.ok_or_else(|| {
            ApiError::invalid_params("tab.grid needs 2-4 distinct panes in the same section")
        })?;
        tab_after(&after, &tab)
    }

    fn tab_zoom_out(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let (_, t) = self.tab_or_selected(&s, p)?;
        let tid = t.id.clone();
        if let Some(z) = t.zoomed_pane_id.clone() {
            self.mutate_flag(|m| m.toggle_zoom(&z))?;
        }
        let after = self.session.snapshot();
        tab_after(&after, &tid)
    }

    fn tab_layout(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let shape = pint(p, &["shape"]).ok_or_else(|| missing("shape"))?;
        if !(2..=4).contains(&shape) {
            return Err(ApiError::invalid_params("shape must be 2, 3 or 4"));
        }
        let vertical = pbool(p, &["stacked"]).unwrap_or(false)
            || pstr(p, &["orientation"]).is_some_and(|o| o.eq_ignore_ascii_case("vertical"));
        let orientation = if vertical {
            GridOrientation::Vertical
        } else {
            GridOrientation::Horizontal
        };
        let ws_id = self.ws_or_focused(&s, p)?.id.clone();
        let (after, id) = self.mutate(|m| {
            let o = m.set_layout(shape as u8, orientation, Some(&ws_id));
            let id = o.created_id.clone();
            (o, id)
        })?;
        let id = id.ok_or_else(|| ApiError::invalid_params("Could not create layout"))?;
        tab_after(&after, &id)
    }

    fn slot_param(p: &Value) -> Result<usize, ApiError> {
        let slot = pint(p, &["slot"]).ok_or_else(|| missing("slot"))?;
        usize::try_from(slot).map_err(|_| ApiError::invalid_params("slot must be >= 0"))
    }

    fn tab_fill_slot(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let (_, t) = self.tab_or_selected(&s, p)?;
        let tid = t.id.clone();
        let slot = Self::slot_param(p)?;
        let pane_q = req_str(p, &["pane"])?;
        let pane = s
            .pane_by_public_id(pane_q)
            .map(|x| x.id.clone())
            .ok_or_else(|| not_found_pane(pane_q))?;
        let ok = self.mutate(|m| {
            let ok = m.fill_slot(&tid, slot, &pane);
            (
                MutationOutcome {
                    changed: ok,
                    ..MutationOutcome::default()
                },
                ok,
            )
        })?;
        if !ok.1 {
            return Err(ApiError::invalid_params("Cannot fill that slot"));
        }
        Ok(json!({"ok": true}))
    }

    fn tab_clear_slot(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let (_, t) = self.tab_or_selected(&s, p)?;
        let tid = t.id.clone();
        let slot = Self::slot_param(p)?;
        let (after, new_tab) = self.mutate(|m| {
            let r = m.clear_slot(&tid, slot);
            (
                MutationOutcome {
                    changed: r.is_some(),
                    ..MutationOutcome::default()
                },
                r,
            )
        })?;
        let new_tab = new_tab.ok_or_else(|| ApiError::invalid_params("Cannot clear that slot"))?;
        tab_after(&after, &new_tab)
    }

    // -----------------------------------------------------------------------
    // Panes
    // -----------------------------------------------------------------------

    fn pane_split(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let axis = match pstr(p, &["direction", "axis"])
            .map(|d| d.to_ascii_lowercase())
            .as_deref()
        {
            None | Some("right" | "horizontal" | "h") => Axis::Horizontal,
            Some("down" | "vertical" | "v") => Axis::Vertical,
            Some(other) => {
                return Err(ApiError::invalid_params(format!(
                    "Invalid direction '{other}': use right, down, horizontal or vertical"
                )))
            }
        };
        let (after, new_id) = self.mutate(|m| {
            let o = m.split_pane(&id, axis, PaneShellSpec::default());
            let n = o.created_id.clone();
            (o, n)
        })?;
        let new_id = new_id.ok_or_else(|| ApiError::invalid_params("Cannot split this pane"))?;
        let (w, t, pane) = locate_pane(&after, &new_id).ok_or_else(|| not_found_pane(&new_id))?;
        let mut v = pane_json(&after, w, t, pane);
        v["source"] = json!(pub_pane(&after, &id));
        Ok(v)
    }

    fn pane_list(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let ws = self.ws_opt(&s, p, &["section", "workspace"])?;
        let tab = match pstr(p, &["tab"]) {
            Some(q) => Some(
                s.tab_by_public_id(q)
                    .map(|t| t.id.clone())
                    .ok_or_else(|| ApiError::not_found(format!("Tab '{q}' not found")))?,
            ),
            None => None,
        };
        let mut out = Vec::new();
        for w in s.workspaces.iter().filter(|w| ws.is_none_or(|f| f.id == w.id)) {
            for t in w.tabs.iter().filter(|t| tab.as_deref().is_none_or(|x| x == t.id)) {
                for pane in t.layout.panes() {
                    out.push(pane_json(&s, w, t, pane));
                }
            }
        }
        Ok(Value::Array(out))
    }

    fn focus_pane_id(&self, id: &str) -> ApiResult {
        let after = self.mutate_flag(|m| m.focus_pane(id))?;
        let pubid = pub_pane(&after, id);
        Ok(json!({"pane": pubid, "id": pubid, "uuid": id}))
    }

    fn pane_focus(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        self.focus_pane_id(&id)
    }

    fn pane_rename(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let title = req_str(p, &["title", "name"])?.to_string();
        let after = self.mutate_flag(|m| m.update_pane(&id, None, None, Some(Some(&title))))?;
        let (w, t, pane) = locate_pane(&after, &id).ok_or_else(|| not_found_pane(&id))?;
        Ok(pane_json(&after, w, t, pane))
    }

    fn pane_close(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let pubid = pub_pane(&s, &id);
        self.mutate(|m| (m.close_pane(&id), ()))?;
        Ok(json!({"pane": pubid, "id": pubid, "uuid": id}))
    }

    fn pane_zoom(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let (_, tab, _) = locate_pane(&s, &id).ok_or_else(|| not_found_pane(&id))?;
        let zoomed = tab.zoomed_pane_id.as_deref() == Some(id.as_str());
        let want = pbool(p, &["on"]).unwrap_or(!zoomed);
        if want != zoomed {
            self.mutate_flag(|m| m.toggle_zoom(&id))?;
        }
        let after = self.session.snapshot();
        let (w, t, pane) = locate_pane(&after, &id).ok_or_else(|| not_found_pane(&id))?;
        Ok(pane_json(&after, w, t, pane))
    }

    fn pane_neighbor(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let dir = match req_str(p, &["direction"])?.to_ascii_lowercase().as_str() {
            "left" => Direction::Left,
            "right" => Direction::Right,
            "up" => Direction::Up,
            "down" => Direction::Down,
            other => {
                return Err(ApiError::invalid_params(format!(
                    "Invalid direction '{other}': use left, right, up or down"
                )))
            }
        };
        let (_, tab, _) = locate_pane(&s, &id).ok_or_else(|| not_found_pane(&id))?;
        let n = tab
            .layout
            .neighbor(&id, dir)
            .ok_or_else(|| ApiError::not_found("No pane in that direction"))?;
        Ok(json!({"neighbor": pub_pane(&s, &n), "uuid": n}))
    }

    // -----------------------------------------------------------------------
    // Terminal I/O
    // -----------------------------------------------------------------------

    /// Waits up to 5 s for the pane's PTY to exist.
    pub(super) fn ensure_pty(&self, pane: &str) -> Result<(), ApiError> {
        let start = self.clock.now();
        loop {
            if self.panes.has_live_pty(pane) {
                return Ok(());
            }
            if self.clock.now().saturating_sub(start) >= PTY_WAIT {
                return Err(ApiError::not_found("pane has no running terminal"));
            }
            self.sleeper.sleep(POLL);
        }
    }

    pub(super) fn send(&self, s: &Session, pane: &str, text: &str) -> ApiResult {
        self.ensure_pty(pane)?;
        self.panes.send_text(pane, text).map_err(ApiError::not_found)?;
        Ok(json!({"pane": pub_pane(s, pane), "sent": true}))
    }

    fn send_keys(&self, s: &Session, pane: &str, p: &Value) -> ApiResult {
        let chords: Vec<String> = match p.get("keys") {
            Some(Value::String(k)) => k.split_whitespace().map(str::to_string).collect(),
            Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            _ => return Err(missing("keys")),
        };
        if chords.is_empty() {
            return Err(missing("keys"));
        }
        let mut bytes = Vec::new();
        for c in &chords {
            bytes.extend(encode_key(c)?);
        }
        // Raw control bytes are valid UTF-8 for every chord the encoder supports.
        let text = String::from_utf8_lossy(&bytes).into_owned();
        self.send(s, pane, &text)
    }

    fn read(&self, s: &Session, pane: &str, p: &Value) -> ApiResult {
        let source = match pstr(p, &["source", "mode"]) {
            None => ReadSource::Visible,
            Some(v) => ReadSource::parse(v).ok_or_else(|| {
                ApiError::invalid_params(format!(
                    "Invalid source '{v}': use visible, recent or detection"
                ))
            })?,
        };
        let count = pint(p, &["lines", "count"]).map_or(100, |n| n.max(1) as usize);
        self.ensure_pty(pane)?;
        let lines = self
            .panes
            .read_lines(pane, source, count)
            .map_err(ApiError::not_found)?;
        Ok(json!({
            "pane": pub_pane(s, pane),
            "source": source.as_str(),
            "text": lines.join("\n"),
            "lines": lines,
        }))
    }

    fn wait_for_output(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let matcher: Box<dyn Fn(&str) -> bool> = if let Some(pat) = pstr(p, &["pattern"]) {
            let re = Regex::new(pat)
                .map_err(|e| ApiError::invalid_params(format!("Invalid pattern: {e}")))?;
            Box::new(move |l| re.is_match(l))
        } else if let Some(text) = pstr(p, &["text"]) {
            let text = text.to_string();
            Box::new(move |l| l.contains(&text))
        } else {
            return Err(missing("pattern"));
        };
        let timeout = timeout_param(p);
        let start = self.clock.now();
        loop {
            let lines = self
                .panes
                .read_lines(&id, ReadSource::Recent, 200)
                .map_err(ApiError::not_found)?;
            if let Some(line) = lines.iter().rev().find(|l| matcher(l)) {
                return Ok(json!({"pane": pub_pane(&s, &id), "matched_line": line}));
            }
            let elapsed = self.clock.now().saturating_sub(start);
            if elapsed >= timeout {
                return Err(ApiError::new(
                    ApiErrorCode::Timeout,
                    "Timed out waiting for output",
                ));
            }
            let slice = (timeout - elapsed).min(Duration::from_millis(250));
            if !self.panes.wait_for_output_change(&id, slice) {
                self.sleeper.sleep(POLL);
            }
        }
    }

    fn process_info(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let (_, _, pane) = locate_pane(&s, &id).ok_or_else(|| not_found_pane(&id))?;
        Ok(json!({
            "pane": pub_pane(&s, &id),
            "shell_pid": self.panes.shell_pid(&id),
            "occupant_pid": self.panes.occupant_pid(&id),
            "cwd": pane.cwd,
            "process": self.panes.process_info(&id),
        }))
    }

    fn processes(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let t = self
            .panes
            .stop_targets(&id)
            .ok_or_else(|| ApiError::not_found("No running process in pane"))?;
        Ok(json!({"pane": pub_pane(&s, &id), "leader": t.leader, "all": t.all}))
    }

    fn signal(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let sig = match pstr(p, &["signal"]).map(str::to_ascii_lowercase).as_deref() {
            None | Some("interrupt") => StopSignal::Interrupt,
            Some("terminate") => StopSignal::Terminate,
            Some("kill") => StopSignal::Kill,
            Some(o) => {
                return Err(ApiError::invalid_params(format!(
                    "Invalid signal '{o}': use interrupt, terminate or kill"
                )))
            }
        };
        let r = self.panes.signal(&id, sig).map_err(ApiError::not_found)?;
        let mut v = serde_json::to_value(r).unwrap_or_else(|_| json!({}));
        v["pane"] = json!(pub_pane(&s, &id));
        Ok(v)
    }

    // -----------------------------------------------------------------------
    // Reports
    // -----------------------------------------------------------------------

    fn report_agent(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let kind = req_str(p, &["agent", "kind"])?.to_string();
        let state_raw = req_str(p, &["state"])?.to_ascii_lowercase();
        let clear = matches!(state_raw.as_str(), "none" | "ended" | "exited");
        let state = if clear {
            None
        } else {
            Some(
                serde_json::from_value::<AgentState>(json!(state_raw)).map_err(|_| {
                    ApiError::invalid_params(format!(
                        "Invalid state '{state_raw}': use working, blocked, done, idle or none"
                    ))
                })?,
            )
        };
        let (_, _, pane) = locate_pane(&s, &id).ok_or_else(|| not_found_pane(&id))?;
        let prev = pane.agent.as_deref().cloned();
        let display = bundled_manifests()
            .ok()
            .and_then(|ms| ms.into_iter().find(|m| m.id == kind))
            .map(|m| m.display_name)
            .unwrap_or_else(|| kind.clone());
        let now = self.clock.now();
        let obs = state.map(|st| AgentObservation {
            kind_id: kind.clone(),
            display_name: display,
            pid: self.panes.occupant_pid(&id).or(prev.as_ref().and_then(|a| a.pid)).unwrap_or(0),
            command_line: prev.as_ref().map(|a| a.command_line.clone()).unwrap_or_default(),
            state: st,
            reason: format!("reported by {}", pstr(p, &["source"]).unwrap_or("api")),
            since_epoch_ms: match &prev {
                Some(a) if a.state == st && a.since_epoch_ms > 0 => a.since_epoch_ms,
                _ => now.as_millis() as u64,
            },
        });
        {
            let mut reports = self.reports.lock().unwrap_or_else(|e| e.into_inner());
            if clear {
                reports.remove(&id);
            } else {
                let cadence = reports.get(&id).map(|r| now.saturating_sub(r.last));
                reports.insert(id.clone(), ReportEntry { last: now, cadence });
            }
        }
        self.mutate_flag(|m| m.set_pane_agent(&id, obs.as_ref()))?;
        Ok(json!({
            "pane": pub_pane(&s, &id),
            "agent": kind,
            "state": if clear { "none".to_string() } else { state_raw },
        }))
    }

    fn report_agent_session(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let kind = req_str(p, &["agent", "kind"])?.to_string();
        let session_ref = req_str(p, &["session", "session_ref"])?.to_string();
        let explicit: Option<Vec<String>> = match p.get("resume_command") {
            Some(Value::String(c)) if !c.trim().is_empty() => Some(split_command_tokens(c)),
            Some(Value::Array(a)) => {
                let v: Vec<String> = a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
                (!v.is_empty()).then_some(v)
            }
            _ => None,
        };
        let manifest: Option<AgentManifest> = bundled_manifests()
            .ok()
            .and_then(|ms| ms.into_iter().find(|m| m.id == kind));
        let resume_line = match (&explicit, &manifest) {
            (Some(argv), _) => Some(argv.join(" ")),
            (None, Some(m)) => build_resume_command(m, &session_ref, ShellQuotingStyle::PowerShell),
            _ => None,
        };
        if let Some(reg) = &self.registry {
            reg.session_reported(&id, &kind, &session_ref, explicit);
        }
        Ok(json!({
            "pane": pub_pane(&s, &id),
            "agent": kind,
            "session": session_ref,
            "resume_command": resume_line,
        }))
    }

    fn report_metadata(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.pane_id(&s, p)?;
        let token = req_str(p, &["token", "key"])?.to_string();
        let value = match p.get("value") {
            Some(Value::String(v)) => v.clone(),
            Some(Value::Null) | None => return Err(missing("value")),
            Some(other) => other.to_string(),
        };
        if let Some(reg) = &self.registry {
            reg.metadata_reported(&id, &token, &value);
        }
        Ok(json!({"pane": pub_pane(&s, &id), "token": token}))
    }

    // -----------------------------------------------------------------------
    // Agents
    // -----------------------------------------------------------------------

    fn agent_state(&self, pane: &str) -> Option<AgentState> {
        let s = self.session.snapshot();
        locate_pane(&s, pane).and_then(|(_, _, p)| p.agent.as_ref().map(|a| a.state))
    }

    fn agent_prompt(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.agent_pane_id(&s, p)?;
        let text = pstr(p, &["text", "prompt"]).ok_or_else(|| missing("text"))?;
        if self.agent_state(&id) == Some(AgentState::Blocked) {
            return Err(ApiError::new(
                ApiErrorCode::AgentBlocked,
                "Agent is blocked waiting for input; refusing to send a prompt",
            ));
        }
        let sent = self.send(&s, &id, &format!("{text}\r"))?;
        let wait = p.get("wait");
        let waiting = match wait {
            Some(Value::Bool(b)) => *b,
            Some(Value::Null) | None => false,
            Some(_) => true,
        };
        if !waiting {
            return Ok(sent);
        }
        let timeout = match wait {
            Some(Value::Number(n)) => Duration::from_millis(n.as_u64().unwrap_or(DEFAULT_WAIT_MS)),
            Some(Value::Object(_)) => timeout_param(wait.unwrap_or(&Value::Null)),
            _ => timeout_param(p),
        };
        self.wait_agent_state(&s, &id, AgentState::Done, timeout)
    }

    fn agent_wait(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.agent_pane_id(&s, p)?;
        let raw = req_str(p, &["until", "state"])?.to_ascii_lowercase();
        let target = match raw.as_str() {
            "done" => AgentState::Done,
            "blocked" => AgentState::Blocked,
            "idle" => AgentState::Idle,
            other => {
                return Err(ApiError::invalid_params(format!(
                    "Invalid state '{other}': must be done, blocked or idle"
                )))
            }
        };
        self.wait_agent_state(&s, &id, target, timeout_param(p))
    }

    /// Polls until the agent reaches `target`; pinned to the occupant PID seen at the start.
    fn wait_agent_state(
        &self,
        s: &Session,
        pane: &str,
        target: AgentState,
        timeout: Duration,
    ) -> ApiResult {
        let pinned = self.panes.occupant_pid(pane).or_else(|| {
            locate_pane(s, pane).and_then(|(_, _, p)| p.agent.as_ref().and_then(|a| a.pid))
        });
        let start = self.clock.now();
        loop {
            if self.panes.occupant_pid(pane) != pinned && pinned.is_some() {
                return Err(ApiError::not_found(
                    "Agent process exited or was replaced while waiting",
                ));
            }
            match self.agent_state(pane) {
                None => return Err(ApiError::not_found("Agent no longer present in pane")),
                Some(st) if st == target => {
                    return Ok(json!({"pane": pub_pane(s, pane), "state": st}));
                }
                _ => {}
            }
            if self.clock.now().saturating_sub(start) >= timeout {
                return Err(ApiError::new(
                    ApiErrorCode::Timeout,
                    "Timed out waiting for agent",
                ));
            }
            self.sleeper.sleep(POLL);
        }
    }

    fn agent_start(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let kind = req_str(p, &["kind", "agent"])?.to_string();
        let manifest = bundled_manifests()
            .ok()
            .and_then(|ms| ms.into_iter().find(|m| m.id.eq_ignore_ascii_case(&kind)))
            .ok_or_else(|| ApiError::invalid_params(format!("Unknown agent kind '{kind}'")))?;
        let style = match pstr(p, &["shell"]).map(str::to_ascii_lowercase).as_deref() {
            Some("cmd") => ShellQuotingStyle::Cmd,
            Some("posix" | "bash" | "sh") => ShellQuotingStyle::Posix,
            _ => ShellQuotingStyle::PowerShell,
        };
        let (view, pane_id) = if pstr(p, &["pane"]).is_some() {
            (s.clone(), self.pane_id(&s, p)?)
        } else {
            let ws_id = self.ws_or_focused(&s, p)?.id.clone();
            let (after, ids) = self.mutate(|m| {
                let o = m.add_tab(Some(&ws_id), None, PaneShellSpec::default());
                let ids = o.secondary_id.clone();
                (o, ids)
            })?;
            let pane = ids.ok_or_else(|| ApiError::not_found("Failed to create pane"))?;
            (after, pane)
        };
        let line = build_launch_command(&manifest, style);
        self.send(&view, &pane_id, &format!("{line}\r"))
    }

    fn agent_rename(&self, p: &Value) -> ApiResult {
        let s = self.session.snapshot();
        let id = self.agent_pane_id(&s, p)?;
        let clear = pbool(p, &["clear"]).unwrap_or(false);
        let label = pstr(p, &["label", "title", "name"]).map(str::to_string);
        if !clear && label.is_none() {
            return Err(missing("label"));
        }
        let after = self.mutate_flag(|m| {
            let custom = if clear { None } else { label.as_deref() };
            m.update_pane(&id, None, None, Some(custom))
        })?;
        let pubid = pub_pane(&after, &id);
        Ok(json!({"pane": pubid, "id": pubid, "uuid": id}))
    }

    // -----------------------------------------------------------------------
    // Notifications
    // -----------------------------------------------------------------------

    fn notification_show(&self, p: &Value) -> ApiResult {
        let title = req_str(p, &["title"])?;
        let body = pstr(p, &["body"]).unwrap_or("");
        let sound = pstr(p, &["sound"]).unwrap_or("none").to_ascii_lowercase();
        if !matches!(sound.as_str(), "none" | "done" | "request") {
            return Err(ApiError::invalid_params(format!(
                "Invalid sound '{sound}': use none, done or request"
            )));
        }
        let s = self.session.snapshot();
        let pane = match pstr(p, &["pane"]) {
            Some(q) => Some(pub_pane(
                &s,
                &s.pane_by_public_id(q).ok_or_else(|| not_found_pane(q))?.id,
            )),
            None => None,
        };
        self.notifier
            .show(title, body, &sound, pane.as_deref(), "api");
        Ok(json!({"sent": true}))
    }
}

fn not_found_pane(q: &str) -> ApiError {
    ApiError::not_found(format!("Pane '{q}' not found"))
}

fn ws_after(s: &Session, id: &str) -> ApiResult {
    s.workspaces
        .iter()
        .find(|w| w.id == id)
        .map(|w| ws_json(s, w, true))
        .ok_or_else(|| ApiError::not_found("Section not found"))
}

fn tab_after(s: &Session, id: &str) -> ApiResult {
    locate_tab(s, id)
        .map(|(w, t)| tab_json(s, w, t))
        .ok_or_else(|| ApiError::not_found("Tab not found"))
}
