//! Tauri v2 desktop backend for AtlasTerm-Win.

pub mod agent_monitor;
pub mod api_host;
pub mod integration_commands;
pub mod keymap;
pub mod notifications;
pub mod pane_host;
pub mod pty_protocol;
pub mod registry_commands;
pub mod session_manager;
pub mod settings_commands;
pub mod shell_layout;
pub mod shell_model;
pub mod tray;
pub mod update_service;
pub mod worktree_commands;
pub mod worktree_service;

use agent_monitor::AgentMonitorService;
use notifications::NotificationService;
use atlasterm_core::agents::{
    build_launch_command, format_command, AgentExplanation, AgentManifest, ShellQuotingStyle,
    StopResult, StopSignal, StopTargets,
};
use atlasterm_core::config::{AppConfig, ConfigStore};
use atlasterm_core::eula::{ensure_spawn_allowed, is_eula_accepted, ACCEPT_EULA_ENV};
use update_service::UpdateService;
use atlasterm_core::api::{ApiEventHub, ApiRouter};
use atlasterm_core::command_log::{CommandLogEvent, MaterializedShims, ShellIntegration};
use atlasterm_core::registry::{
    unix_now_secs, CommandLogLimits, SessionEndReason, SessionRegistry, SessionWorkspaceInfo,
};
use atlasterm_core::session::{Axis, Direction, GridOrientation, MutationOutcome};
use atlasterm_core::terminal::{PaneSize, ShellKind, ShellProfile};
use atlasterm_win::pipe_server::PipeServerHandle;
use pane_host::{
    CommandLogSink, FrameSink, PaneExitSink, PaneRegistry, PaneSpawnRequest, PaneSpawnResponse,
};
use serde::Serialize;
use session_manager::{SessionManager, SessionStatePayload};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, Theme};
use tracing::warn;

pub struct AppState {
    pub panes: Arc<PaneRegistry>,
    pub sessions: Arc<SessionManager>,
    pub registry: Arc<SessionRegistry>,
    pub monitor: Arc<AgentMonitorService>,
    pub notifications: Arc<NotificationService>,
    pub event_hub: Arc<ApiEventHub>,
    pub api_router: Mutex<Option<Arc<ApiRouter>>>,
    pub pipe_server: Mutex<Option<PipeServerHandle>>,
    pub shims: Option<MaterializedShims>,
    pub pending_shell_resumes: Arc<Mutex<HashMap<String, String>>>,
    pub input_buffers: Arc<Mutex<HashMap<String, String>>>,
    pub config: Arc<ConfigStore>,
    /// `--accept-eula` / `ATLASTERM_ACCEPT_EULA=1` for this process only (never persisted).
    pub eula_override: bool,
    pub launch: Mutex<LaunchFlags>,
    pub updates: Arc<UpdateService>,
}

/// First-run state for the Default Folder prompt.
#[derive(Debug, Clone, Copy, Default)]
pub struct LaunchFlags {
    pub started_fresh: bool,
    pub folder_prompt_answered: bool,
}

impl AppState {
    /// True when the license agreement is accepted (persisted, or overridden for this process).
    pub fn eula_ok(&self) -> bool {
        self.eula_ok_for(&self.config.load())
    }

    pub(crate) fn eula_ok_for(&self, cfg: &AppConfig) -> bool {
        self.eula_override || is_eula_accepted(cfg.eula_accepted_version, &[], None)
    }
}

/// Deletes ended sessions older than `days` (0 = keep forever). Returns the number removed.
pub(crate) fn prune_session_history(registry: &SessionRegistry, days: u32) -> usize {
    if days == 0 {
        return 0;
    }
    registry.prune_sessions_older_than(unix_now_secs() - f64::from(days) * 86_400.0)
}

impl Default for AppState {
    fn default() -> Self {
        let data_dir = atlasterm_win::data_dir();
        let config = Arc::new(ConfigStore::new(data_dir.join("config.json")));
        let cfg = config.load();
        let args: Vec<String> = std::env::args().collect();
        let eula_override =
            is_eula_accepted(0, &args, std::env::var(ACCEPT_EULA_ENV).ok().as_deref());
        let db_path = data_dir.join("sessions.db");
        let registry = match SessionRegistry::open(&db_path, CommandLogLimits::default()) {
            Ok(reg) => {
                reg.command_log().prune();
                Arc::new(reg)
            }
            Err(err) => {
                warn!(error = %err, "failed to open sessions.db; falling back to in-memory");
                Arc::new(
                    SessionRegistry::in_memory(CommandLogLimits::default())
                        .expect("in-memory sqlite failed"),
                )
            }
        };
        let shims = match ShellIntegration::materialize(&data_dir.join("shell-integration")) {
            Ok(s) => Some(s),
            Err(err) => {
                warn!(error = %err, "failed to materialize shell integration shims");
                None
            }
        };
        prune_session_history(&registry, cfg.session_history_days);
        let panes = Arc::new(PaneRegistry::new());
        let event_hub = Arc::new(ApiEventHub::new());
        let sessions = Arc::new(
            SessionManager::load_default(
                session_manager::resolve_startup_folder(&cfg),
                cfg.default_shell_id.clone(),
            )
            .with_event_hub(Arc::clone(&event_hub)),
        );
        let launch = LaunchFlags {
            started_fresh: sessions.started_fresh(),
            folder_prompt_answered: false,
        };
        let monitor = Arc::new(AgentMonitorService::new(
            Arc::clone(&panes),
            Arc::clone(&sessions),
            Arc::clone(&registry),
        ));
        Self {
            panes,
            sessions,
            registry,
            monitor,
            notifications: Arc::new(NotificationService::for_app(Arc::clone(&config))),
            event_hub,
            api_router: Mutex::new(None),
            pipe_server: Mutex::new(None),
            shims,
            pending_shell_resumes: Arc::new(Mutex::new(HashMap::new())),
            input_buffers: Arc::new(Mutex::new(HashMap::new())),
            updates: Arc::new(UpdateService::new(Arc::clone(&config))),
            config,
            eula_override,
            launch: Mutex::new(launch),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppBootstrapInfo {
    pub app_name: &'static str,
    pub version: &'static str,
    pub default_shell: String,
    pub default_cwd: String,
    pub data_dir: String,
    pub pipe_path: String,
    pub manifest_count: usize,
    pub available_shells: Vec<ShellProfile>,
}

pub(crate) fn close_removed_pane_ids(
    panes: &PaneRegistry,
    monitor: &AgentMonitorService,
    input_buffers: &Mutex<HashMap<String, String>>,
    closed_pane_ids: &[String],
) {
    for pane_id in closed_pane_ids {
        panes.close(pane_id);
        monitor.forget_pane(pane_id, None);
        input_buffers
            .lock()
            .expect("input_buffers poisoned")
            .remove(pane_id);
    }
}

fn close_removed_panes(state: &AppState, payload: &SessionStatePayload) {
    close_removed_pane_ids(
        &state.panes,
        &state.monitor,
        &state.input_buffers,
        &payload.closed_pane_ids,
    );
}

pub(crate) fn write_pane_input(
    panes: &PaneRegistry,
    registry: &SessionRegistry,
    input_buffers: &Mutex<HashMap<String, String>>,
    pane_id: &str,
    data: &str,
) -> Result<(), String> {
    let host = panes.get(pane_id).map_err(|err| err.to_string())?;
    host.write(data.as_bytes()).map_err(|err| err.to_string())?;

    // Observe typed lines for open agent sessions so the first prompt becomes the session title.
    if registry.agent_session_for_pane(pane_id).is_some() {
        let mut completed_lines = Vec::new();
        {
            let mut buffers = input_buffers.lock().expect("input_buffers poisoned");
            let buf = buffers.entry(pane_id.to_string()).or_default();
            for ch in data.chars() {
                match ch {
                    '\r' | '\n' => {
                        if !buf.is_empty() {
                            completed_lines.push(std::mem::take(buf));
                        }
                    }
                    '\x08' | '\x7f' => {
                        buf.pop();
                    }
                    '\x03' | '\x15' => {
                        buf.clear();
                    }
                    c if !c.is_control() && buf.len() < 512 => {
                        buf.push(c);
                    }
                    _ => {}
                }
            }
        }
        for line in completed_lines {
            registry.input_observed(pane_id, &line);
        }
    }

    Ok(())
}

#[tauri::command]
fn get_bootstrap_info(state: State<'_, AppState>) -> AppBootstrapInfo {
    let manifest_count = atlasterm_core::agents::bundled_manifests()
        .map(|m| m.len())
        .unwrap_or(0);
    AppBootstrapInfo {
        app_name: atlasterm_core::APP_NAME,
        version: atlasterm_core::VERSION,
        default_shell: atlasterm_win::resolve_default_shell().display().to_string(),
        default_cwd: atlasterm_win::default_cwd().display().to_string(),
        data_dir: atlasterm_win::data_dir().display().to_string(),
        pipe_path: atlasterm_win::default_pipe_path(),
        manifest_count,
        available_shells: state.sessions.available_shells(),
    }
}

#[tauri::command]
fn shells_list(state: State<'_, AppState>) -> Vec<ShellProfile> {
    state.sessions.refresh_shells()
}

#[tauri::command]
fn set_window_theme(app: AppHandle, theme: String) -> Result<(), String> {
    apply_window_theme(&app, &theme);
    Ok(())
}

/// Sets every window's title-bar theme (`light`, `dark`, anything else = system) and emits
/// `theme-changed`.
pub(crate) fn apply_window_theme(app: &AppHandle, theme: &str) {
    let target = match theme.to_ascii_lowercase().as_str() {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    };
    for (_, win) in app.webview_windows() {
        let _ = win.set_theme(target);
    }
    let _ = app.emit("theme-changed", theme);
}

// -----------------------------------------------------------------------------
// PTY commands
// -----------------------------------------------------------------------------

#[tauri::command]
async fn pane_spawn(
    app: AppHandle,
    state: State<'_, AppState>,
    mut request: PaneSpawnRequest,
    on_event: Channel<InvokeResponseBody>,
) -> Result<PaneSpawnResponse, String> {
    let cfg = state.config.load();
    ensure_spawn_allowed(state.eula_ok_for(&cfg))?;
    request.output_limit_kb = Some(cfg.command_output_limit_kb);

    let pane_id_opt = request
        .pane_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(ref pane_id) = pane_id_opt {
        for (key, value) in api_host::pane_spawn_env(&state.sessions, pane_id) {
            request.env.insert(key, value);
        }
        let section_env =
            worktree_service::section_env_for_pane(&state.sessions.snapshot().session, pane_id);
        if !section_env.is_empty() {
            request.env = worktree_service::merge_worktree_env(&section_env, &request.env);
        }
    } else {
        let pipe_path = atlasterm_win::default_pipe_path();
        if !pipe_path.trim().is_empty() {
            request
                .env
                .insert("ATLASTERM_SOCKET".to_string(), pipe_path);
        }
    }

    let resolved_shell = request
        .shell
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| atlasterm_win::resolve_default_shell().display().to_string());
    if let Some(shims) = state.shims.as_ref().filter(|_| cfg.shell_integration) {
        request.args = ShellIntegration::wrap_launch_args(
            &resolved_shell,
            request.args.take(),
            shims,
            &request.env,
        );
    }

    let launch_cmd = {
        let mut cmd = vec![resolved_shell.clone()];
        if let Some(ref args) = request.args {
            cmd.extend(args.iter().cloned());
        }
        cmd
    };

    let sink: FrameSink = Arc::new(move |frame| {
        on_event.send(InvokeResponseBody::Raw(frame)).is_ok()
    });

    let registry_for_cmd = Arc::clone(&state.registry);
    let sessions_for_cmd = Arc::clone(&state.sessions);
    let app_for_cmd = app.clone();
    // Read live so Settings changes apply to already-running panes.
    let config_for_cmd = Arc::clone(&state.config);
    let command_sink: CommandLogSink = Arc::new(move |pane_id, event| {
        let now = unix_now_secs();
        match &event {
            CommandLogEvent::CwdChanged { cwd } => {
                registry_for_cmd.shell_cwd_changed(pane_id, cwd, now);
                let (payload, changed) = sessions_for_cmd.mutate_ephemeral(|m| MutationOutcome {
                    changed: m.update_pane(pane_id, None, Some(cwd), None),
                    ..MutationOutcome::default()
                });
                if changed {
                    let _ = app_for_cmd.emit("session-updated", payload);
                }
                if config_for_cmd.load().group_sessions_by_folder {
                    sessions_for_cmd.schedule_folder_reconcile(app_for_cmd.clone());
                }
            }
            CommandLogEvent::CommandStarted { .. } => {
                if let Some(session_id) = registry_for_cmd.shell_session_for_pane(pane_id) {
                    registry_for_cmd.command_log().append(&event, &session_id, true);
                }
            }
            CommandLogEvent::CommandEnded { .. } => {
                if let Some(session_id) = registry_for_cmd.shell_session_for_pane(pane_id) {
                    registry_for_cmd
                        .command_log()
                        .append(&event, &session_id, config_for_cmd.load().log_command_output);
                    registry_for_cmd.command_log().flush();
                    let _ = app_for_cmd.emit("registry-changed", ());
                }
            }
            CommandLogEvent::PromptShown => {}
        }
    });

    let registry_for_exit = Arc::clone(&state.registry);
    let sessions_for_exit = Arc::clone(&state.sessions);
    let app_for_exit = app.clone();
    let exit_sink: PaneExitSink = Arc::new(move |pane_id, _code| {
        let now = unix_now_secs();
        let section_id = sessions_for_exit
            .snapshot()
            .session
            .workspace_for_pane(pane_id)
            .map(|w| w.id.clone());
        registry_for_exit.agent_ended(pane_id, SessionEndReason::Exited, now);
        registry_for_exit.shell_ended(
            pane_id,
            SessionEndReason::Exited,
            now,
            section_id.as_deref(),
        );
        let _ = app_for_exit.emit("registry-changed", ());
    });

    let runtime = tokio::runtime::Handle::current();
    let response = state
        .panes
        .spawn_with_hooks(request, sink, &runtime, Some(command_sink), Some(exit_sink))
        .map_err(|err| err.to_string())?;

    // Register or resume the shell row in sessions.db.
    let resumed_shell_id = state
        .pending_shell_resumes
        .lock()
        .expect("pending_shell_resumes poisoned")
        .remove(&response.pane_id);
    let now = unix_now_secs();
    if let Some(existing_id) = resumed_shell_id {
        state.registry.shell_resumed(
            &existing_id,
            &response.pane_id,
            Some(&response.pane_id),
            &response.cwd,
            now,
        );
    } else {
        let snapshot = state.sessions.snapshot();
        let ws = snapshot.session.workspace_for_pane(&response.pane_id);
        let pane = snapshot.session.find_pane(&response.pane_id);
        let ws_info = SessionWorkspaceInfo {
            name: ws
                .map(|w| w.name.clone())
                .unwrap_or_else(|| "Workspace".into()),
            root: ws
                .map(|w| w.root.clone())
                .unwrap_or_else(|| response.cwd.clone()),
            repo_root: ws.and_then(|w| w.repo_root.clone()),
            branch: ws.and_then(|w| w.branch.clone()),
        };
        let logging_disabled = ws.is_some_and(|w| w.logging_disabled);
        let title = pane.map(|p| p.display_title());
        state.registry.shell_started(
            &response.pane_id,
            Some(&response.pane_id),
            &launch_cmd,
            &ws_info,
            &response.cwd,
            title.as_deref(),
            logging_disabled,
            now,
        );
    }
    let _ = app.emit("registry-changed", ());

    Ok(response)
}

#[tauri::command]
fn pane_write(state: State<'_, AppState>, pane_id: String, data: String) -> Result<(), String> {
    write_pane_input(
        &state.panes,
        &state.registry,
        &state.input_buffers,
        &pane_id,
        &data,
    )
}

#[tauri::command]
fn pane_resize(
    state: State<'_, AppState>,
    pane_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let host = state.panes.get(&pane_id).map_err(|err| err.to_string())?;
    host.request_resize(PaneSize::clamped(cols, rows));
    Ok(())
}

#[tauri::command]
fn pane_ack_output(
    state: State<'_, AppState>,
    pane_id: String,
    bytes: usize,
) -> Result<(), String> {
    let host = state.panes.get(&pane_id).map_err(|err| err.to_string())?;
    host.ack_output(bytes);
    Ok(())
}

#[tauri::command]
fn pane_close(state: State<'_, AppState>, pane_id: String) -> Result<bool, String> {
    let section_id = state
        .sessions
        .snapshot()
        .session
        .workspace_for_pane(&pane_id)
        .map(|w| w.id.clone());
    state.monitor.forget_pane(&pane_id, section_id.as_deref());
    state
        .input_buffers
        .lock()
        .expect("input_buffers poisoned")
        .remove(&pane_id);
    Ok(state.panes.close(&pane_id))
}

#[tauri::command]
fn pane_read_screen(
    state: State<'_, AppState>,
    pane_id: String,
    last_lines: Option<usize>,
) -> Result<Vec<String>, String> {
    let host = state.panes.get(&pane_id).map_err(|err| err.to_string())?;
    Ok(host.read_screen(last_lines.unwrap_or(50)))
}

// -----------------------------------------------------------------------------
// Agent detection & Stop Process commands (Phase 3)
// -----------------------------------------------------------------------------

#[tauri::command]
fn agents_manifests(state: State<'_, AppState>) -> Vec<AgentManifest> {
    state.monitor.bundled_manifests()
}

#[tauri::command]
fn agent_explain(state: State<'_, AppState>, pane_id: String) -> Option<AgentExplanation> {
    state.monitor.explain(&pane_id)
}

#[tauri::command]
fn agent_mark_seen(state: State<'_, AppState>, pane_id: String) -> SessionStatePayload {
    state.monitor.mark_seen(&pane_id)
}

#[tauri::command]
fn notification_test(state: State<'_, AppState>) {
    state.notifications.show_test();
}

#[tauri::command]
fn agent_focus_next_blocked(state: State<'_, AppState>) -> SessionStatePayload {
    state.sessions.mutate(|m| {
        let focused = m.focus_next_blocked();
        MutationOutcome {
            changed: focused.is_some(),
            created_id: focused,
            ..MutationOutcome::default()
        }
    })
}

#[tauri::command]
fn agent_launch_command(
    state: State<'_, AppState>,
    manifest_id: String,
    shell_id: Option<String>,
) -> Result<String, String> {
    let manifests = state.monitor.bundled_manifests();
    let manifest = manifests
        .iter()
        .find(|m| m.id == manifest_id)
        .ok_or_else(|| format!("unknown agent manifest '{manifest_id}'"))?;
    let shells = state.sessions.available_shells();
    let kind = shell_id
        .as_deref()
        .and_then(|id| shells.iter().find(|s| s.id == id))
        .or_else(|| shells.iter().find(|s| s.is_default))
        .map(|s| s.kind)
        .unwrap_or(ShellKind::WindowsPowerShell);
    let style = ShellQuotingStyle::from(kind);
    let overrides = state.config.load().agent_launch_overrides;
    Ok(match overrides.get(&manifest.id) {
        Some(argv) if !argv.is_empty() => format_command(argv, style),
        _ => build_launch_command(manifest, style),
    })
}

#[tauri::command]
fn pane_processes(state: State<'_, AppState>, pane_id: String) -> Option<StopTargets> {
    state.monitor.stop_targets(&pane_id)
}

#[tauri::command]
fn pane_stop_process(
    state: State<'_, AppState>,
    pane_id: String,
    signal: StopSignal,
) -> Result<StopResult, String> {
    state.monitor.stop_process(&pane_id, signal)
}

#[tauri::command]
fn pane_check_alive(state: State<'_, AppState>, pids: Vec<u32>) -> Vec<u32> {
    state.monitor.check_alive(&pids)
}

// -----------------------------------------------------------------------------
// Session & Layout commands (Phase 2)
// -----------------------------------------------------------------------------

#[tauri::command]
fn session_get(state: State<'_, AppState>) -> SessionStatePayload {
    state.sessions.snapshot()
}

#[tauri::command]
fn session_create_section(
    state: State<'_, AppState>,
    name: String,
    default_folder: Option<String>,
) -> SessionStatePayload {
    state
        .sessions
        .mutate(|m| m.create_section(&name, default_folder.as_deref()))
}

#[tauri::command]
fn session_rename_section(
    state: State<'_, AppState>,
    section_id: String,
    name: String,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.rename_section(&section_id, &name),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_set_section_folder(
    state: State<'_, AppState>,
    section_id: String,
    folder: String,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.set_section_default_folder(&section_id, &folder),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_remove_section(
    state: State<'_, AppState>,
    section_id: String,
    move_tabs_to: Option<String>,
    delete_saved_commands: Option<bool>,
) -> SessionStatePayload {
    let payload = state
        .sessions
        .mutate(|m| m.remove_section(&section_id, move_tabs_to.as_deref()));
    if delete_saved_commands.unwrap_or(false) {
        state
            .registry
            .saved_commands()
            .delete_section_entries(&section_id);
    } else {
        state
            .registry
            .saved_commands()
            .move_section_entries_to_all(&section_id);
    }
    close_removed_panes(&state, &payload);
    payload
}

#[tauri::command]
fn session_focus_section(state: State<'_, AppState>, section_id: String) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.focus_section(&section_id),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_focus_section_offset(state: State<'_, AppState>, delta: isize) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.focus_section_offset(delta).is_some(),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_set_section_collapsed(
    state: State<'_, AppState>,
    section_id: String,
    collapsed: bool,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.set_section_collapsed(&section_id, collapsed),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_add_tab(
    state: State<'_, AppState>,
    section_id: Option<String>,
    cwd: Option<String>,
    shell_id: Option<String>,
    custom_title: Option<String>,
) -> SessionStatePayload {
    let spec = state
        .sessions
        .resolve_shell_spec(shell_id.as_deref(), custom_title);
    state
        .sessions
        .mutate(|m| m.add_tab(section_id.as_deref(), cwd.as_deref(), spec))
}

#[tauri::command]
fn session_close_tab(state: State<'_, AppState>, tab_id: String) -> SessionStatePayload {
    let payload = state.sessions.mutate(|m| m.close_tab(&tab_id));
    close_removed_panes(&state, &payload);
    payload
}

#[tauri::command]
fn session_select_tab(state: State<'_, AppState>, tab_id: String) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.select_tab(&tab_id),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_select_tab_offset(state: State<'_, AppState>, delta: isize) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.select_tab_offset(delta).is_some(),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_select_tab_index(state: State<'_, AppState>, index: usize) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.select_tab_index(index).is_some(),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_rename_tab(
    state: State<'_, AppState>,
    tab_id: String,
    title: Option<String>,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.rename_tab(&tab_id, title.as_deref()),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_move_tab(
    state: State<'_, AppState>,
    tab_id: String,
    target_section_id: String,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.move_tab(&tab_id, &target_section_id),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_split_pane(
    state: State<'_, AppState>,
    pane_id: String,
    axis: Axis,
    shell_id: Option<String>,
    custom_title: Option<String>,
) -> SessionStatePayload {
    let spec = state
        .sessions
        .resolve_shell_spec(shell_id.as_deref(), custom_title);
    state.sessions.mutate(|m| m.split_pane(&pane_id, axis, spec))
}

#[tauri::command]
fn session_close_pane(state: State<'_, AppState>, pane_id: String) -> SessionStatePayload {
    let payload = state.sessions.mutate(|m| m.close_pane(&pane_id));
    close_removed_panes(&state, &payload);
    payload
}

#[tauri::command]
fn session_focus_pane(state: State<'_, AppState>, pane_id: String) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.focus_pane(&pane_id),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_focus_pane_direction(
    state: State<'_, AppState>,
    direction: Direction,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.focus_pane_direction(direction).is_some(),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_toggle_zoom(state: State<'_, AppState>, pane_id: String) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.toggle_zoom(&pane_id),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_set_ratio(
    state: State<'_, AppState>,
    split_id: String,
    ratio: f64,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.set_ratio(&split_id, ratio),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_update_pane(
    state: State<'_, AppState>,
    pane_id: String,
    title: Option<String>,
    cwd: Option<String>,
    custom_title: Option<Option<String>>,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.update_pane(
            &pane_id,
            title.as_deref(),
            cwd.as_deref(),
            custom_title.as_ref().map(|o| o.as_deref()),
        ),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_set_layout(
    state: State<'_, AppState>,
    shape: u8,
    orientation: Option<GridOrientation>,
    section_id: Option<String>,
) -> SessionStatePayload {
    state.sessions.mutate(|m| {
        m.set_layout(
            shape,
            orientation.unwrap_or(GridOrientation::Horizontal),
            section_id.as_deref(),
        )
    })
}

#[tauri::command]
fn session_fill_slot(
    state: State<'_, AppState>,
    tab_id: String,
    slot: usize,
    pane_id: String,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.fill_slot(&tab_id, slot, &pane_id),
        ..MutationOutcome::default()
    })
}

#[tauri::command]
fn session_create_pane_in_slot(
    state: State<'_, AppState>,
    tab_id: String,
    slot: usize,
    cwd: Option<String>,
    shell_id: Option<String>,
    custom_title: Option<String>,
) -> SessionStatePayload {
    let spec = state
        .sessions
        .resolve_shell_spec(shell_id.as_deref(), custom_title);
    state
        .sessions
        .mutate(|m| m.create_pane_in_slot(&tab_id, slot, cwd.as_deref(), spec))
}

#[tauri::command]
fn session_clear_slot(
    state: State<'_, AppState>,
    tab_id: String,
    slot: usize,
) -> SessionStatePayload {
    state.sessions.mutate(|m| {
        let created_id = m.clear_slot(&tab_id, slot);
        MutationOutcome {
            changed: created_id.is_some(),
            created_id,
            ..MutationOutcome::default()
        }
    })
}

#[tauri::command]
fn session_expand_session(
    state: State<'_, AppState>,
    tab_id: Option<String>,
) -> SessionStatePayload {
    state.sessions.mutate(|m| {
        let created = m.expand_session(tab_id.as_deref());
        MutationOutcome {
            changed: !created.is_empty(),
            ..MutationOutcome::default()
        }
    })
}

#[tauri::command]
fn session_arrange_grid(
    state: State<'_, AppState>,
    pane_ids: Vec<String>,
) -> SessionStatePayload {
    state.sessions.mutate(|m| {
        let created_id = m.arrange_grid(&pane_ids);
        MutationOutcome {
            changed: created_id.is_some(),
            created_id,
            ..MutationOutcome::default()
        }
    })
}

#[tauri::command]
fn session_toggle_sidebar(state: State<'_, AppState>) -> SessionStatePayload {
    state.sessions.mutate(|m| {
        m.toggle_sidebar();
        MutationOutcome {
            changed: true,
            ..MutationOutcome::default()
        }
    })
}

#[tauri::command]
fn session_toggle_inspector(state: State<'_, AppState>) -> SessionStatePayload {
    state.sessions.mutate(|m| {
        m.toggle_inspector();
        MutationOutcome {
            changed: true,
            ..MutationOutcome::default()
        }
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .manage(AppState::default())
        .setup(|app| {
            let state = app.state::<AppState>();
            let handle = app.handle().clone();
            atlasterm_win::toast::set_app_user_model_id(&app.config().identifier);
            if let Err(err) = tray::create_tray(&handle) {
                warn!(error = %err, "failed to create tray icon");
            }
            state.notifications.start(handle.clone());
            state.monitor.start(handle.clone());
            api_host::start_pipe_server(&state, handle);
            integration_commands::spawn_startup_refresh();
            state.updates.start(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let keep = window.state::<AppState>().config.load().keep_running_in_tray;
                if keep {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap_info,
            shells_list,
            set_window_theme,
            pane_spawn,
            pane_write,
            pane_resize,
            pane_ack_output,
            pane_close,
            pane_read_screen,
            agents_manifests,
            agent_explain,
            agent_mark_seen,
            agent_focus_next_blocked,
            notification_test,
            agent_launch_command,
            pane_processes,
            pane_stop_process,
            pane_check_alive,
            session_get,
            session_create_section,
            session_rename_section,
            session_set_section_folder,
            session_remove_section,
            session_focus_section,
            session_focus_section_offset,
            session_set_section_collapsed,
            session_add_tab,
            session_close_tab,
            session_select_tab,
            session_select_tab_offset,
            session_select_tab_index,
            session_rename_tab,
            session_move_tab,
            session_split_pane,
            session_close_pane,
            session_focus_pane,
            session_focus_pane_direction,
            session_toggle_zoom,
            session_set_ratio,
            session_update_pane,
            session_set_layout,
            session_fill_slot,
            session_create_pane_in_slot,
            session_clear_slot,
            session_expand_session,
            session_arrange_grid,
            session_toggle_sidebar,
            session_toggle_inspector,
            registry_commands::commands_for_pane,
            registry_commands::commands_search,
            registry_commands::registry_ranked_commands,
            registry_commands::saved_commands_list,
            registry_commands::saved_command_save,
            registry_commands::saved_command_delete,
            registry_commands::saved_command_delete_by_source,
            registry_commands::saved_command_move,
            registry_commands::saved_command_reorder,
            registry_commands::saved_command_run,
            registry_commands::selection_to_command,
            registry_commands::section_saved_command_count,
            registry_commands::session_set_section_logging_disabled,
            registry_commands::registry_list_sessions,
            registry_commands::registry_recent_sessions,
            registry_commands::registry_pane_session,
            registry_commands::registry_rename_session,
            registry_commands::registry_relocate_session,
            registry_commands::registry_forget_session,
            registry_commands::registry_resume_session,
            registry_commands::open_sessions_window,
            integration_commands::integrations_status,
            integration_commands::integrations_pending_offer,
            integration_commands::integrations_install,
            integration_commands::integrations_uninstall,
            integration_commands::atlas_path_status,
            integration_commands::atlas_path_install,
            integration_commands::integrations_mark_offered,
            settings_commands::app_launch_state,
            settings_commands::eula_accept,
            settings_commands::app_quit,
            settings_commands::eula_info,
            settings_commands::default_folder_pick,
            settings_commands::default_folder_set,
            settings_commands::config_get,
            settings_commands::config_update,
            settings_commands::themes_list,
            settings_commands::open_data_folder,
            settings_commands::agents_reload_manifests,
            settings_commands::agent_launch_override_set,
            settings_commands::shell_integration_snippet,
            settings_commands::registry_clear_ended_history,
            settings_commands::open_settings_window,
            update_service::update_check_now,
            update_service::update_current_notice,
            update_service::update_show_banner,
            update_service::update_skip_version,
            update_service::update_open_download,
            worktree_commands::worktree_status,
            worktree_commands::worktree_list,
            worktree_commands::worktree_bootstrap_preview,
            worktree_commands::worktree_create,
            worktree_commands::worktree_open,
            worktree_commands::worktree_remove,
            worktree_commands::worktree_reveal,
            worktree_commands::worktree_rerun_setup,
        ])
        .build(tauri::generate_context!())
        .expect("error while building AtlasTerm");

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            let state = app_handle.state::<AppState>();
            state.monitor.stop();
            state.notifications.stop();
            if let Some(handle) = state
                .pipe_server
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            {
                handle.shutdown();
            }
            // Quitting at the EULA must not write session.json, so the next launch is still
            // fresh and still shows the Default Folder prompt.
            if state.eula_ok() {
                state.registry.app_will_terminate(unix_now_secs());
                state.sessions.flush();
            }
            state.panes.close_all();
        }
    });
}
