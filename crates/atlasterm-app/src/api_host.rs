//! Application-side wiring for `atlasterm-core::api::ApiRouter` and `atlasterm-win::pipe_server`.
//!
//! Implements `SessionAccess`, `PaneRuntime`, `Notifier`, and `SessionResumer` over `AppState`,
//! exposes the pure pane-spawn environment helper (`build_pane_spawn_env`), and manages the
//! Named Pipe server lifecycle.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use atlasterm_core::agents::{
    AgentExplanation, ProcessInfoRecord, StopResult, StopSignal, StopTargets,
};
use atlasterm_core::api::{
    ApiError, ApiErrorCode, ApiEventHub, ApiRouter, Clock, MutateFn, Notifier, PaneRuntime,
    ReadSource, RouterDeps, SessionAccess, SessionResumer, Sleeper, WorktreeCreateRequest,
    WorktreeRuntime, WorktreeRuntimeError,
};
use atlasterm_core::notify::NotificationSound;
use atlasterm_core::registry::{ResumeTarget, SessionRegistry};
use atlasterm_core::session::Session;
use atlasterm_win::pipe_server::{PipeServer, RequestHandler};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tracing::{info, warn};

use crate::agent_monitor::AgentMonitorService;
use crate::notifications::NotificationService;
use crate::pane_host::PaneRegistry;
use crate::registry_commands::{resume_session, ResumePaneCommandEvent};
use crate::session_manager::{SessionManager, SessionStatePayload};
use crate::worktree_service::{CreateWorktreeRequest, WorktreeService};
use crate::AppState;

/// Builds the `ATLASTERM_*` environment entries for a spawned pane by looking up its short
/// public ID from `SessionManager::snapshot()` (falling back to `pane_id` when unknown) and
/// pairing it with `atlasterm_win::default_pipe_path()`.
pub fn pane_spawn_env(sessions: &SessionManager, pane_id: &str) -> BTreeMap<String, String> {
    let snapshot = sessions.snapshot();
    let pipe_path = atlasterm_win::default_pipe_path();
    build_pane_spawn_env(&snapshot.session, pane_id, &pipe_path, &BTreeMap::new())
}

/// Builds the per-pane environment overrides injected at ConPTY spawn time.
///
/// Sets `ATLASTERM_PANE` to the pane's short public ID (e.g. `w1:p1`), falling back to
/// `internal_pane_id` only if the session has no public ID for it, and sets `ATLASTERM_SOCKET`
/// to `pipe_path`. Existing keys in `base_env` are preserved.
pub fn build_pane_spawn_env(
    session: &Session,
    internal_pane_id: &str,
    pipe_path: &str,
    base_env: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut env = base_env.clone();
    let public_pane_id = session
        .public_id_of_pane(internal_pane_id)
        .unwrap_or_else(|| internal_pane_id.to_string());
    if !public_pane_id.trim().is_empty() {
        env.insert("ATLASTERM_PANE".to_string(), public_pane_id);
    }
    if !pipe_path.trim().is_empty() {
        env.insert("ATLASTERM_SOCKET".to_string(), pipe_path.to_string());
    }
    env
}

/// Returns `true` for normalized RPC method names that mutate `SessionRegistry` directly
/// inside `ApiRouter` and therefore need a `"registry-changed"` UI event after succeeding.
pub fn is_registry_write_method(method: &str) -> bool {
    matches!(
        method,
        "pane.report_agent_session"
            | "pane.report_metadata"
            | "history.rename"
            | "history.forget"
            | "history.prune"
            | "commands.saved.save"
            | "commands.saved.add"
            | "commands.saved.delete"
    )
}

/// Sink for frontend Tauri events emitted by `ApiHost`, abstracted so tests run headlessly.
pub trait UiEventSink: Send + Sync {
    fn emit_session_updated(&self, payload: &SessionStatePayload);
    fn emit_registry_changed(&self);
    fn emit_resume_pane_command(&self, pane_id: &str, command: &str);
    fn app_handle(&self) -> Option<&AppHandle> {
        None
    }
}

/// Production `UiEventSink` backed by a live `tauri::AppHandle`.
pub struct TauriUiSink {
    app: AppHandle,
}

impl TauriUiSink {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

impl UiEventSink for TauriUiSink {
    fn emit_session_updated(&self, payload: &SessionStatePayload) {
        let _ = self.app.emit("session-updated", payload.clone());
    }

    fn emit_registry_changed(&self) {
        let _ = self.app.emit("registry-changed", ());
    }

    fn emit_resume_pane_command(&self, pane_id: &str, command: &str) {
        let _ = self.app.emit(
            "resume-pane-command",
            ResumePaneCommandEvent {
                pane_id: pane_id.to_string(),
                command: command.to_string(),
            },
        );
    }

    fn app_handle(&self) -> Option<&AppHandle> {
        Some(&self.app)
    }
}

/// No-op `UiEventSink` for headless callers and tests.
pub struct NoopUiSink;

impl UiEventSink for NoopUiSink {
    fn emit_session_updated(&self, _payload: &SessionStatePayload) {}
    fn emit_registry_changed(&self) {}
    fn emit_resume_pane_command(&self, _pane_id: &str, _command: &str) {}
}

/// Wakes the native UI thread. Production uses `atlasterm_win::d2d_window::WindowWaker`
/// (`PostMessageW(hwnd, WM_ATLAS_WAKE, ..)`); tests inject a fake poster.
pub trait WakePoster: Send + Sync {
    /// Requests a wake; returns whether a message was posted (wakes coalesce).
    fn post_wake(&self) -> bool;
}

#[cfg(windows)]
impl WakePoster for atlasterm_win::d2d_window::WindowWaker {
    fn post_wake(&self) -> bool {
        self.wake()
    }
}

/// UI event queued by [`NativeUiSink`] for the shell to drain on `WM_ATLAS_WAKE`.
#[derive(Debug, Clone)]
pub enum UiEvent {
    SessionUpdated(Box<SessionStatePayload>),
    RegistryChanged,
    ResumePaneCommand { pane_id: String, command: String },
}

/// Production `UiEventSink` for the native shell: queues events in-process and wakes the main
/// window through a [`WakePoster`]. Background services (`PaneHost` output, `CommandLogSink`,
/// `AgentMonitorService`, `NotificationService`, `UpdateService`) share the same waker via
/// [`NativeUiSink::wake`].
pub struct NativeUiSink {
    poster: Arc<dyn WakePoster>,
    queue: Mutex<Vec<UiEvent>>,
}

impl NativeUiSink {
    pub fn new(poster: Arc<dyn WakePoster>) -> Self {
        Self {
            poster,
            queue: Mutex::new(Vec::new()),
        }
    }

    /// Wakes the UI thread without queuing an event (output frames, monitor ticks, toasts).
    pub fn wake(&self) -> bool {
        self.poster.post_wake()
    }

    /// The shared poster, for services that wake the window directly.
    pub fn poster(&self) -> Arc<dyn WakePoster> {
        Arc::clone(&self.poster)
    }

    /// Takes all queued events in arrival order (called on the UI thread).
    pub fn drain_events(&self) -> Vec<UiEvent> {
        std::mem::take(&mut *self.queue.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn push(&self, event: UiEvent) {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(event);
        self.poster.post_wake();
    }
}

impl UiEventSink for NativeUiSink {
    fn emit_session_updated(&self, payload: &SessionStatePayload) {
        self.push(UiEvent::SessionUpdated(Box::new(payload.clone())));
    }

    fn emit_registry_changed(&self) {
        self.push(UiEvent::RegistryChanged);
    }

    fn emit_resume_pane_command(&self, pane_id: &str, command: &str) {
        self.push(UiEvent::ResumePaneCommand {
            pane_id: pane_id.to_string(),
            command: command.to_string(),
        });
    }
}

/// Monotonic wall-anchored clock: advances strictly by `Instant::elapsed()` from startup epoch.
pub struct SystemClock {
    epoch_origin: Duration,
    instant_origin: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        let epoch_origin = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Self {
            epoch_origin,
            instant_origin: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.epoch_origin + self.instant_origin.elapsed()
    }
}

/// Production blocking sleeper used on `spawn_blocking` RPC threads.
pub struct ThreadSleeper;

impl Sleeper for ThreadSleeper {
    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// Implements all `atlasterm-core::api` runtime traits over `AppState` components.
pub struct ApiHost {
    sessions: Arc<SessionManager>,
    panes: Arc<PaneRegistry>,
    monitor: Arc<AgentMonitorService>,
    registry: Arc<SessionRegistry>,
    pending_shell_resumes: Arc<Mutex<HashMap<String, String>>>,
    input_buffers: Arc<Mutex<HashMap<String, String>>>,
    ui: Arc<dyn UiEventSink>,
    notifications: Option<Arc<NotificationService>>,
}

impl ApiHost {
    pub fn new(
        sessions: Arc<SessionManager>,
        panes: Arc<PaneRegistry>,
        monitor: Arc<AgentMonitorService>,
        registry: Arc<SessionRegistry>,
        pending_shell_resumes: Arc<Mutex<HashMap<String, String>>>,
        input_buffers: Arc<Mutex<HashMap<String, String>>>,
        ui: Arc<dyn UiEventSink>,
    ) -> Self {
        Self {
            sessions,
            panes,
            monitor,
            registry,
            pending_shell_resumes,
            input_buffers,
            ui,
            notifications: None,
        }
    }

    /// Routes `notification.show` through `service` (without one, requests are only logged).
    pub fn with_notifications(mut self, service: Arc<NotificationService>) -> Self {
        self.notifications = Some(service);
        self
    }

    pub fn from_app_state(state: &AppState, ui: Arc<dyn UiEventSink>) -> Self {
        Self::new(
            Arc::clone(&state.sessions),
            Arc::clone(&state.panes),
            Arc::clone(&state.monitor),
            Arc::clone(&state.registry),
            Arc::clone(&state.pending_shell_resumes),
            Arc::clone(&state.input_buffers),
            ui,
        )
        .with_notifications(Arc::clone(&state.notifications))
    }
}

impl SessionAccess for ApiHost {
    fn snapshot(&self) -> Session {
        self.sessions.snapshot().session
    }

    fn mutate(&self, f: MutateFn<'_>) -> Session {
        // `ApiRouter::mutate` computes and publishes `diff_session_events` itself, so avoid
        // double-publishing from `SessionManager` while still persisting via autosave.
        let (payload, changed) = self.sessions.mutate_without_events(f);
        if !payload.closed_pane_ids.is_empty() {
            crate::close_removed_pane_ids(
                &self.panes,
                &self.monitor,
                &self.input_buffers,
                &payload.closed_pane_ids,
            );
            self.ui.emit_registry_changed();
        }
        if changed {
            self.ui.emit_session_updated(&payload);
        }
        payload.session
    }
}

impl PaneRuntime for ApiHost {
    fn send_text(&self, pane: &str, text: &str) -> Result<(), String> {
        crate::write_pane_input(&self.panes, &self.registry, &self.input_buffers, pane, text)
    }

    fn read_lines(
        &self,
        pane: &str,
        source: ReadSource,
        count: usize,
    ) -> Result<Vec<String>, String> {
        let host = self.panes.get(pane).map_err(|err| err.to_string())?;
        let lines = match source {
            ReadSource::Visible | ReadSource::Detection => host.read_screen(count),
            ReadSource::Recent => host.read_recent(count),
        };
        Ok(lines)
    }

    fn shell_pid(&self, pane: &str) -> Option<u32> {
        self.panes.get(pane).ok().and_then(|host| host.pid())
    }

    fn occupant_pid(&self, pane: &str) -> Option<u32> {
        self.monitor.stop_targets(pane).map(|t| t.leader.pid)
    }

    fn process_info(&self, pane: &str) -> Option<ProcessInfoRecord> {
        self.monitor.process_info(pane)
    }

    fn explain(&self, pane: &str) -> Option<AgentExplanation> {
        self.monitor.explain(pane)
    }

    fn stop_targets(&self, pane: &str) -> Option<StopTargets> {
        self.monitor.stop_targets(pane)
    }

    fn signal(&self, pane: &str, signal: StopSignal) -> Result<StopResult, String> {
        self.monitor.stop_process(pane, signal)
    }

    fn has_live_pty(&self, pane: &str) -> bool {
        self.panes.get(pane).is_ok()
    }

    fn wait_for_output_change(&self, pane: &str, timeout: Duration) -> bool {
        self.panes
            .get(pane)
            .is_ok_and(|host| host.wait_for_output_change(timeout))
    }
}

impl Notifier for ApiHost {
    fn show(&self, title: &str, body: &str, sound: &str, pane: Option<&str>, source: &str) {
        info!(
            title,
            body,
            sound,
            pane = ?pane,
            source,
            "api notification"
        );
        let Some(service) = &self.notifications else {
            return;
        };
        let request = explicit_notification(&self.sessions.snapshot().session, pane, source);
        service.show(
            title,
            (!body.is_empty()).then(|| body.to_string()),
            NotificationSound::parse(sound),
            request.pane_id,
            &request.source,
            request.agent_kind.as_deref(),
        );
    }
}

/// Internal pane ID, source and agent kind for an explicit `notification.show` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplicitNotification {
    pub pane_id: Option<String>,
    pub source: String,
    pub agent_kind: Option<String>,
}

/// Resolves a public (`w1:p3`) or internal pane ID to the internal ID and its agent kind, and
/// maps the router's generic `"api"` (or empty) source to `"cli"`.
pub fn explicit_notification(
    session: &Session,
    pane: Option<&str>,
    source: &str,
) -> ExplicitNotification {
    let target = pane.and_then(|q| session.pane_by_public_id(q).or_else(|| session.find_pane(q)));
    let source = match source.trim() {
        "" | "api" => "cli".to_string(),
        other => other.to_string(),
    };
    ExplicitNotification {
        pane_id: target.map(|p| p.id.clone()),
        source,
        agent_kind: target
            .and_then(|p| p.agent.as_ref())
            .map(|a| a.kind_id.clone())
            .filter(|k| !k.is_empty()),
    }
}

impl SessionResumer for ApiHost {
    fn resume(&self, session_id: &str, _params: &Value) -> Result<Value, ApiError> {
        let response = resume_session(
            &self.sessions,
            &self.registry,
            &self.pending_shell_resumes,
            session_id,
            None,
            self.ui.app_handle(),
        )
        .map_err(|msg| {
            if msg.contains("not found") {
                ApiError::not_found(msg)
            } else {
                ApiError::new(ApiErrorCode::Unsupported, msg)
            }
        })?;

        // When running without a Tauri AppHandle (e.g. headless tests), mirror the UI events
        // through the injected sink so callers can observe them.
        if self.ui.app_handle().is_none() {
            if let Some(ref payload) = response.session_payload {
                self.ui.emit_session_updated(payload);
            }
            if !matches!(
                response.target,
                ResumeTarget::FocusPane { .. } | ResumeTarget::MissingRoot { .. }
            ) {
                self.ui.emit_registry_changed();
            }
            if let (Some(pid), Some(cmd)) = (&response.pane_id, &response.resume_line) {
                self.ui.emit_resume_pane_command(pid, cmd);
            }
        }

        if let ResumeTarget::MissingRoot { root } = response.target {
            return Err(ApiError::not_found(format!(
                "Workspace directory no longer exists: {root}"
            )));
        }

        let session = self.sessions.snapshot().session;
        let pane_uuid = response.pane_id;
        let pane_pub = pane_uuid
            .as_deref()
            .and_then(|u| session.public_id_of_pane(u))
            .or_else(|| pane_uuid.clone());
        let action = match &response.target {
            ResumeTarget::FocusPane { .. } => "focus_pane",
            ResumeTarget::NewTab { .. } => "new_tab",
            ResumeTarget::NewWorkspace { .. } => "new_workspace",
            ResumeTarget::MissingRoot { .. } => "missing_root",
        };

        Ok(json!({
            "session": session_id,
            "id": pane_pub,
            "pane": pane_pub,
            "uuid": pane_uuid,
            "action": action,
            "resume_command": response.resume_line,
        }))
    }
}

/// `WorktreeRuntime` for the RPC router, delegating to the same [`WorktreeService`] as the
/// Tauri commands. Session changes are mirrored to the UI through the injected sink.
pub struct ApiWorktreeRuntime {
    service: WorktreeService,
    sessions: Arc<SessionManager>,
    ui: Arc<dyn UiEventSink>,
}

impl ApiWorktreeRuntime {
    /// Wraps `service`; hub publishing is disabled because the router publishes diffs itself.
    pub fn new(
        service: WorktreeService,
        sessions: Arc<SessionManager>,
        ui: Arc<dyn UiEventSink>,
    ) -> Self {
        Self {
            service: service.without_hub_events(),
            sessions,
            ui,
        }
    }

    /// Production runtime over `AppState`: real git and NTFS, auto-commands through `ui`.
    pub fn from_app_state(state: &AppState, ui: Arc<dyn UiEventSink>) -> Self {
        let sink_ui = Arc::clone(&ui);
        let closer_ui = Arc::clone(&ui);
        let panes = Arc::clone(&state.panes);
        let monitor = Arc::clone(&state.monitor);
        let input_buffers = Arc::clone(&state.input_buffers);
        let service = WorktreeService::windows(Arc::new(move |pane_id: &str, command: &str| {
            sink_ui.emit_resume_pane_command(pane_id, command);
        }))
        .with_pane_closer(Arc::new(move |ids: &[String]| {
            crate::close_removed_pane_ids(&panes, &monitor, &input_buffers, ids);
            closer_ui.emit_registry_changed();
        }))
        .with_manifests(state.monitor.bundled_manifests());
        Self::new(service, Arc::clone(&state.sessions), ui)
    }
}

impl WorktreeRuntime for ApiWorktreeRuntime {
    fn list(&self, repo: &str) -> Result<Value, WorktreeRuntimeError> {
        let rows = self.service.list(&self.sessions, repo)?;
        Ok(Value::Array(
            rows.into_iter()
                .map(|row| {
                    json!({
                        "path": row.info.path,
                        "head": row.info.head,
                        "branch": row.info.branch,
                        "is_main": row.info.is_main,
                        "is_bare": row.info.is_bare,
                        "detached": row.info.detached,
                        "locked": row.info.locked,
                        "prunable": row.info.prunable,
                        "section_id": row.section_id,
                    })
                })
                .collect(),
        ))
    }

    fn create(&self, request: WorktreeCreateRequest) -> Result<Value, WorktreeRuntimeError> {
        let branch = request.branch.clone();
        let response = self.service.create(
            &self.sessions,
            CreateWorktreeRequest {
                repo: request.repo,
                branch: request.branch,
                base: request.base,
                location: request.location,
                bootstrap: request.bootstrap,
                agent: request.agent,
                shell_id: None,
            },
        )?;
        self.ui.emit_session_updated(&response.payload);
        Ok(json!({
            "path": response.path,
            "branch": branch,
            "section_id": response.section_id,
            "pane_id": response.pane_id,
            "bootstrap": response.report,
        }))
    }

    fn open(&self, path: &str, label: Option<&str>) -> Result<Value, WorktreeRuntimeError> {
        let response = self.service.open(&self.sessions, path, label)?;
        self.ui.emit_session_updated(&response.payload);
        Ok(json!({
            "path": response.path,
            "section_id": response.section_id,
            "pane_id": response.pane_id,
            "focused_existing": response.focused_existing,
        }))
    }

    fn remove(&self, path: &str, force: bool) -> Result<Value, WorktreeRuntimeError> {
        let response = self.service.remove(&self.sessions, path, force)?;
        self.ui.emit_session_updated(&response.payload);
        Ok(json!({
            "path": response.path,
            "section_id": response.section_id,
            "removed": true,
            "unlinked": response.unlinked,
        }))
    }
}

/// Builds an `ApiRouter` over `host`, wiring `ReportPrecedence` into `monitor` via a `Weak` ref.
pub fn build_router_with_clock(
    host: Arc<ApiHost>,
    monitor: &AgentMonitorService,
    registry: Arc<SessionRegistry>,
    hub: Arc<ApiEventHub>,
    clock: Arc<dyn Clock>,
    sleeper: Arc<dyn Sleeper>,
) -> Arc<ApiRouter> {
    build_router_with_worktrees(host, monitor, registry, hub, clock, sleeper, None)
}

/// Like [`build_router_with_clock`], plus an optional `worktree.*` runtime.
pub fn build_router_with_worktrees(
    host: Arc<ApiHost>,
    monitor: &AgentMonitorService,
    registry: Arc<SessionRegistry>,
    hub: Arc<ApiEventHub>,
    clock: Arc<dyn Clock>,
    sleeper: Arc<dyn Sleeper>,
    worktrees: Option<Arc<dyn WorktreeRuntime>>,
) -> Arc<ApiRouter> {
    let mut router = ApiRouter::new(RouterDeps {
        session: Arc::clone(&host) as Arc<dyn SessionAccess>,
        panes: Arc::clone(&host) as Arc<dyn PaneRuntime>,
        notifier: Arc::clone(&host) as Arc<dyn Notifier>,
        clock,
        sleeper,
        resumer: host as Arc<dyn SessionResumer>,
        registry: Some(registry),
        hub,
    });
    if let Some(worktrees) = worktrees {
        router = router.with_worktrees(worktrees);
    }
    let router = Arc::new(router);

    let weak_router = Arc::downgrade(&router);
    monitor.set_detection_gate(Arc::new(move |pane_id| {
        weak_router
            .upgrade()
            .is_none_or(|r| r.detection_allowed(pane_id))
    }));

    router
}

/// Wraps `router.handle` into a `PipeServer` `RequestHandler` that emits `"registry-changed"`
/// after successful registry-mutating RPC calls.
pub fn make_request_handler(router: Arc<ApiRouter>, ui: Arc<dyn UiEventSink>) -> RequestHandler {
    Arc::new(move |req, conn| {
        let method = req.method.replace('-', "_");
        let outcome = router.handle(req, conn);
        if outcome.response().ok && is_registry_write_method(&method) {
            ui.emit_registry_changed();
        }
        outcome
    })
}

/// Starts the local Named Pipe IPC server in `AppState`. Logs a warning and continues if
/// binding fails (for example when another instance already owns the pipe).
pub fn start_pipe_server(state: &AppState, app_handle: AppHandle) {
    start_pipe_server_with_sink(state, Arc::new(TauriUiSink::new(app_handle)));
}

/// Starts the Named Pipe IPC server with an explicit UI sink (e.g. [`NativeUiSink`]).
pub fn start_pipe_server_with_sink(state: &AppState, ui: Arc<dyn UiEventSink>) {
    let host = Arc::new(ApiHost::from_app_state(state, Arc::clone(&ui)));
    let worktrees: Arc<dyn WorktreeRuntime> =
        Arc::new(ApiWorktreeRuntime::from_app_state(state, Arc::clone(&ui)));
    let router = build_router_with_worktrees(
        host,
        &state.monitor,
        Arc::clone(&state.registry),
        Arc::clone(&state.event_hub),
        Arc::new(SystemClock::new()),
        Arc::new(ThreadSleeper),
        Some(worktrees),
    );
    *state
        .api_router
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&router));

    let pipe_path = atlasterm_win::default_pipe_path();
    let handler = make_request_handler(router, ui);
    match PipeServer::start(&pipe_path, handler, Arc::clone(&state.event_hub)) {
        Ok(handle) => {
            *state
                .pipe_server
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(handle);
            info!(pipe = %pipe_path, "IPC named pipe server started");
        }
        Err(err) => {
            warn!(
                pipe = %pipe_path,
                error = %err,
                "failed to bind IPC named pipe; continuing without IPC"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlasterm_core::agents::{AgentObservation, AgentState};
    use atlasterm_core::api::{ApiRequest, PublicId, RequestId};
    use atlasterm_core::git::NoopGitProbe;
    use atlasterm_core::notify::NotificationPrefs;
    use crate::notifications::{NotificationSinks, ToastPayload};
    use atlasterm_core::registry::{CommandLogLimits, SessionWorkspaceInfo};
    use atlasterm_core::session::Axis;
    use std::path::PathBuf;

    #[derive(Default)]
    struct RecordingSink {
        session_updates: Mutex<usize>,
        registry_changes: Mutex<usize>,
        resume_commands: Mutex<Vec<(String, String)>>,
    }

    impl UiEventSink for RecordingSink {
        fn emit_session_updated(&self, _payload: &SessionStatePayload) {
            *self.session_updates.lock().unwrap() += 1;
        }
        fn emit_registry_changed(&self) {
            *self.registry_changes.lock().unwrap() += 1;
        }
        fn emit_resume_pane_command(&self, pane_id: &str, command: &str) {
            self.resume_commands
                .lock()
                .unwrap()
                .push((pane_id.to_string(), command.to_string()));
        }
    }

    #[derive(Default)]
    struct RecordingToasts {
        toasts: Mutex<Vec<ToastPayload>>,
    }

    impl NotificationSinks for RecordingToasts {
        fn emit_toast(&self, payload: ToastPayload) {
            self.toasts.lock().unwrap().push(payload);
        }
        fn show_system(&self, _title: &str, _body: Option<&str>, _pane: Option<&str>) -> bool {
            true
        }
        fn play_sound(&self, _sound: NotificationSound) {}
        fn request_attention(&self) {}
    }

    struct FakeClock(Mutex<Duration>);
    impl Clock for FakeClock {
        fn now(&self) -> Duration {
            *self.0.lock().unwrap()
        }
    }
    struct NoopSleeper;
    impl Sleeper for NoopSleeper {
        fn sleep(&self, _duration: Duration) {}
    }

    struct TestHarness {
        dir: PathBuf,
        sessions: Arc<SessionManager>,
        monitor: Arc<AgentMonitorService>,
        registry: Arc<SessionRegistry>,
        hub: Arc<ApiEventHub>,
        sink: Arc<RecordingSink>,
        toasts: Arc<RecordingToasts>,
        clock: Arc<FakeClock>,
        router: Arc<ApiRouter>,
        handler: RequestHandler,
    }

    impl TestHarness {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "atlasterm-apihost-test-{}",
                uuid::Uuid::new_v4()
            ));
            let _ = std::fs::create_dir_all(&dir);
            let hub = Arc::new(ApiEventHub::new());
            let sessions = Arc::new(
                SessionManager::in_dir(
                    dir.clone(),
                    dir.display().to_string(),
                    Arc::new(NoopGitProbe),
                    Vec::new(),
                )
                .with_event_hub(Arc::clone(&hub)),
            );
            let panes = Arc::new(PaneRegistry::new());
            let registry = Arc::new(
                SessionRegistry::in_memory(CommandLogLimits::default())
                    .expect("in-memory sqlite"),
            );
            let monitor = Arc::new(AgentMonitorService::new(
                Arc::clone(&panes),
                Arc::clone(&sessions),
                Arc::clone(&registry),
            ));
            let sink = Arc::new(RecordingSink::default());
            let toasts = Arc::new(RecordingToasts::default());
            let host = Arc::new(ApiHost::new(
                Arc::clone(&sessions),
                panes,
                Arc::clone(&monitor),
                Arc::clone(&registry),
                Arc::new(Mutex::new(HashMap::new())),
                Arc::new(Mutex::new(HashMap::new())),
                Arc::clone(&sink) as Arc<dyn UiEventSink>,
            )
            .with_notifications(Arc::new(NotificationService::new(
                Arc::clone(&toasts) as Arc<dyn NotificationSinks>,
                Arc::new(NotificationPrefs::default),
                Arc::new(|| true),
                None,
            ))));
            let clock = Arc::new(FakeClock(Mutex::new(Duration::from_secs(100))));
            let router = build_router_with_clock(
                host,
                &monitor,
                Arc::clone(&registry),
                Arc::clone(&hub),
                Arc::clone(&clock) as Arc<dyn Clock>,
                Arc::new(NoopSleeper),
            );
            let handler = make_request_handler(
                Arc::clone(&router),
                Arc::clone(&sink) as Arc<dyn UiEventSink>,
            );
            Self {
                dir,
                sessions,
                monitor,
                registry,
                hub,
                sink,
                toasts,
                clock,
                router,
                handler,
            }
        }

        fn call(&self, method: &str, params: Value) -> atlasterm_core::api::ApiResponse {
            let req = ApiRequest {
                id: RequestId::Int(1),
                method: method.to_string(),
                params,
            };
            (self.handler)(req, 1).response().clone()
        }
    }

    impl Drop for TestHarness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn is_public_pane_id(s: &str) -> bool {
        matches!(PublicId::parse(s), Ok(PublicId::Pane { .. }))
    }

    #[test]
    fn api_host_pane_spawn_env_sets_public_id_and_socket() {
        let dir = std::env::temp_dir().join(format!(
            "atlasterm-apihost-env-{}",
            uuid::Uuid::new_v4()
        ));
        let sm = SessionManager::in_dir(
            dir.clone(),
            r"C:\Workspace".to_string(),
            Arc::new(NoopGitProbe),
            Vec::new(),
        );
        let snap = sm.snapshot();
        let pane_uuid = snap.session.workspaces[0].tabs[0]
            .layout
            .first_pane()
            .expect("initial pane")
            .id
            .clone();

        let pipe = atlasterm_win::default_pipe_path();
        let mut base = BTreeMap::new();
        base.insert("CUSTOM_VAR".to_string(), "1".to_string());

        let env = build_pane_spawn_env(&snap.session, &pane_uuid, &pipe, &base);
        let pane_env = env.get("ATLASTERM_PANE").expect("ATLASTERM_PANE set");
        assert!(
            is_public_pane_id(pane_env),
            "expected ^w\\d+:p\\d+$, got '{pane_env}'"
        );
        assert_eq!(pane_env, "w1:p1");
        assert_eq!(env.get("ATLASTERM_SOCKET").map(String::as_str), Some(pipe.as_str()));
        assert_eq!(env.get("CUSTOM_VAR").map(String::as_str), Some("1"));

        // Unknown pane falls back to the internal UUID.
        let fallback = build_pane_spawn_env(&snap.session, "unknown-uuid", &pipe, &BTreeMap::new());
        assert_eq!(
            fallback.get("ATLASTERM_PANE").map(String::as_str),
            Some("unknown-uuid")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn api_host_mutations_emit_session_updated_and_single_hub_events() {
        let h = TestHarness::new();
        h.hub.subscribe(42, vec!["pane.*".to_string()]);

        // 1. RPC mutation publishes pane.created once and emits session-updated.
        let resp = h.call("pane.split", json!({"pane": "w1:p1", "direction": "right"}));
        assert!(resp.ok, "pane.split failed: {:?}", resp.error);
        assert_eq!(*h.sink.session_updates.lock().unwrap(), 1);
        let rpc_events: Vec<String> = h.hub.drain(42).into_iter().map(|e| e.event).collect();
        assert_eq!(
            rpc_events.iter().filter(|e| *e == "pane.created").count(),
            1,
            "RPC mutation must publish pane.created exactly once: {rpc_events:?}"
        );

        // 2. Direct UI mutation through SessionManager also publishes pane.created to the hub.
        let first_uuid = h.sessions.snapshot().session.workspaces[0].tabs[0]
            .layout
            .first_pane()
            .unwrap()
            .id
            .clone();
        h.sessions.mutate(|m| {
            m.split_pane(&first_uuid, Axis::Vertical, Default::default())
        });
        let ui_events: Vec<String> = h.hub.drain(42).into_iter().map(|e| e.event).collect();
        assert!(
            ui_events.iter().any(|e| e == "pane.created"),
            "UI mutation must publish pane.created: {ui_events:?}"
        );
    }

    #[test]
    fn api_host_notification_and_registry_writes_emit_ui_events() {
        let h = TestHarness::new();

        let n = h.call(
            "notification.show",
            json!({"title": "Build done", "body": "All green", "sound": "done", "pane": "w1:p1"}),
        );
        assert!(n.ok, "notification.show failed: {:?}", n.error);
        let pane_uuid = h.sessions.snapshot().session.workspaces[0].tabs[0]
            .layout
            .first_pane()
            .unwrap()
            .id
            .clone();
        let notes = h.toasts.toasts.lock().unwrap().clone();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].title, "Build done");
        assert_eq!(notes[0].body.as_deref(), Some("All green"));
        assert_eq!(notes[0].sound, "done");
        assert_eq!(notes[0].pane_id.as_deref(), Some(pane_uuid.as_str()));
        assert_eq!(notes[0].source, "cli");

        let before_reg = *h.sink.registry_changes.lock().unwrap();
        let saved = h.call(
            "commands.saved.save",
            json!({"name": "test", "scope": "all", "text": "cargo test"}),
        );
        assert!(saved.ok, "commands.saved.save failed: {:?}", saved.error);
        assert_eq!(*h.sink.registry_changes.lock().unwrap(), before_reg + 1);
    }

    #[test]
    fn api_host_report_precedence_blocks_detector_until_expired() {
        let h = TestHarness::new();
        let pane_uuid = h.sessions.snapshot().session.workspaces[0].tabs[0]
            .layout
            .first_pane()
            .unwrap()
            .id
            .clone();
        h.hub.subscribe(7, vec!["pane.*".to_string()]);

        let rep = h.call(
            "pane.report_agent",
            json!({"pane": "w1:p1", "agent": "claude", "state": "working"}),
        );
        assert!(rep.ok, "report_agent failed: {:?}", rep.error);
        assert!(!h.router.detection_allowed(&pane_uuid));
        let _ = h.hub.drain(7);

        // Detector observes Done at t = 102s (within 5s window): must NOT override Working.
        *h.clock.0.lock().unwrap() = Duration::from_secs(102);
        let detected_done = AgentObservation {
            kind_id: "claude".into(),
            display_name: "Claude Code".into(),
            pid: 4242,
            command_line: "claude.exe".into(),
            state: AgentState::Done,
            reason: "screen match".into(),
            since_epoch_ms: 102_000,
        };
        let (payload_blocked, _) = h
            .monitor
            .apply_observations(vec![(pane_uuid.clone(), Some(detected_done.clone()))]);
        assert!(payload_blocked.is_none());
        assert_eq!(
            h.sessions
                .snapshot()
                .session
                .find_pane(&pane_uuid)
                .unwrap()
                .agent
                .as_ref()
                .unwrap()
                .state,
            AgentState::Working
        );

        // Advance past the 5s window (t = 107s): detection overrides and publishes status change.
        *h.clock.0.lock().unwrap() = Duration::from_secs(107);
        assert!(h.router.detection_allowed(&pane_uuid));
        let (payload_allowed, _) = h
            .monitor
            .apply_observations(vec![(pane_uuid.clone(), Some(detected_done))]);
        assert!(payload_allowed.is_some());
        assert_eq!(
            h.sessions
                .snapshot()
                .session
                .find_pane(&pane_uuid)
                .unwrap()
                .agent
                .as_ref()
                .unwrap()
                .state,
            AgentState::Done
        );
        let events = h.hub.drain(7);
        assert!(
            events.iter().any(|e| e.event == "pane.agent_status_changed"),
            "expected pane.agent_status_changed, got {events:?}"
        );
    }

    #[test]
    fn api_host_history_resume_opens_tab_and_returns_public_pane_id() {
        let h = TestHarness::new();
        let ws_dir = h.dir.display().to_string();
        let ws_info = SessionWorkspaceInfo {
            name: "Test".into(),
            root: ws_dir.clone(),
            repo_root: None,
            branch: None,
        };
        let sess_id = h.registry.shell_started(
            "old-pane-uuid",
            Some("old-pane-uuid"),
            &["pwsh.exe".into()],
            &ws_info,
            &ws_dir,
            Some("My Shell"),
            false,
            1000.0,
        );
        h.registry.shell_ended(
            "old-pane-uuid",
            atlasterm_core::registry::SessionEndReason::Exited,
            1010.0,
            None,
        );

        let resp = h.call("history.resume", json!({"id": sess_id}));
        assert!(resp.ok, "history.resume failed: {:?}", resp.error);
        let result = resp.result.expect("result");
        let pane = result["pane"].as_str().expect("pane public id");
        assert!(is_public_pane_id(pane), "expected public pane id, got {pane}");
        assert!(result["uuid"].as_str().is_some());
        assert_eq!(*h.sink.registry_changes.lock().unwrap(), 1);
    }

    struct CountingPoster(std::sync::atomic::AtomicUsize);

    impl WakePoster for CountingPoster {
        fn post_wake(&self) -> bool {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            true
        }
    }

    #[test]
    fn native_ui_sink_queues_events_and_wakes() {
        let poster = Arc::new(CountingPoster(Default::default()));
        let sink = NativeUiSink::new(Arc::clone(&poster) as Arc<dyn WakePoster>);
        sink.emit_registry_changed();
        sink.emit_resume_pane_command("p1", "claude --resume x");
        assert!(sink.wake());
        assert_eq!(poster.0.load(std::sync::atomic::Ordering::SeqCst), 3);
        let events = sink.drain_events();
        assert!(matches!(events[0], UiEvent::RegistryChanged));
        assert!(matches!(
            &events[1],
            UiEvent::ResumePaneCommand { pane_id, .. } if pane_id == "p1"
        ));
        assert!(sink.drain_events().is_empty());
    }
}
