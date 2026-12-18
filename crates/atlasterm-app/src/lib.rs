//! AtlasTerm for Windows: the native Win32 + Direct2D desktop host.
//!
//! `AtlasTerm.exe` runs a pure Win32 message loop ([`shell_window`]); everything the shell does
//! is a plain in-process call into the services below (no WebView, no IPC to a frontend).

pub mod agent_monitor;
pub mod api_host;
pub mod integration_commands;
pub mod keymap;
pub mod modal_layer;
pub mod notifications;
pub mod pane_host;
pub mod pty_protocol;
pub mod registry_commands;
pub mod session_manager;
pub mod sessions_window;
pub mod settings_commands;
pub mod settings_window;
pub mod shell_layout;
pub mod shell_model;
pub mod shell_window;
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
use api_host::{emit_json, UiEventSink};
use atlasterm_core::api::{ApiEventHub, ApiRouter};
use atlasterm_core::command_log::{CommandLogEvent, MaterializedShims, ShellIntegration};
use atlasterm_core::registry::{
    unix_now_secs, CommandLogLimits, SessionEndReason, SessionRegistry, SessionWorkspaceInfo,
};
use atlasterm_core::session::{Axis, Direction, GridOrientation, MutationOutcome};
use atlasterm_core::terminal::{PaneSize, ShellKind, ShellProfile};
use atlasterm_win::pipe_server::PipeServerHandle;
use pane_host::{
    CommandLogSink, PaneEventSink, PaneExitSink, PaneRegistry, PaneSpawnRequest,
    PaneSpawnResponse,
};
use pty_protocol::PaneEvent;
use serde::Serialize;
use session_manager::{SessionManager, SessionStatePayload};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tracing::warn;

/// AppUserModelID for toasts, the taskbar and the tray.
pub const APP_USER_MODEL_ID: &str = "com.atlasterm.windows";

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
    /// Output bytes per pane rendered since the last ACK (credit/ACK backpressure).
    pub pending_acks: Arc<Mutex<HashMap<String, usize>>>,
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
    /// Acknowledges every output batch the shell has rendered so the pane pipelines may send
    /// more (512 KB in-flight cap per pane).
    pub fn ack_rendered_output(&self) {
        let pending = std::mem::take(
            &mut *self.pending_acks.lock().unwrap_or_else(|e| e.into_inner()),
        );
        for (pane_id, bytes) in pending {
            if let Ok(host) = self.panes.get(&pane_id) {
                host.ack_output(bytes);
            }
        }
    }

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
            pending_acks: Arc::new(Mutex::new(HashMap::new())),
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
pub fn get_bootstrap_info(state: &AppState) -> AppBootstrapInfo {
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
pub fn shells_list(state: &AppState) -> Vec<ShellProfile> {
    state.sessions.refresh_shells()
}
pub fn set_window_theme(ui: &dyn UiEventSink, theme: String) -> Result<(), String> {
    apply_window_theme(ui, &theme);
    Ok(())
}

/// Sets the window title-bar theme (`light`, `dark`, anything else = system): emits
/// `theme-changed`, which the shell applies to its windows.
pub(crate) fn apply_window_theme(ui: &dyn UiEventSink, theme: &str) {
    emit_json(ui, "theme-changed", theme);
}

// -----------------------------------------------------------------------------
// PTY commands
// -----------------------------------------------------------------------------
/// Spawns the ConPTY session for a pane. Output never crosses a channel: the pipeline updates
/// the pane's VT shadow, records the batch for ACK and wakes the shell, which reads
/// `PaneHost::surface_snapshot` in-process.
pub fn pane_spawn(
    ui: &Arc<dyn UiEventSink>,
    state: &AppState,
    runtime: &tokio::runtime::Handle,
    mut request: PaneSpawnRequest,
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

    let pane_key = pane_id_opt.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    request.pane_id = Some(pane_key.clone());
    let sink: PaneEventSink = {
        let ui = Arc::clone(ui);
        let pending_acks = Arc::clone(&state.pending_acks);
        Arc::new(move |event| {
            if let PaneEvent::Output { bytes, .. } = event {
                *pending_acks
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .entry(pane_key.clone())
                    .or_default() += bytes;
            }
            ui.wake();
            true
        })
    };

    let registry_for_cmd = Arc::clone(&state.registry);
    let sessions_for_cmd = Arc::clone(&state.sessions);
    let ui_for_cmd = Arc::clone(ui);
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
                    ui_for_cmd.emit_session_updated(&payload);
                }
                if config_for_cmd.load().group_sessions_by_folder {
                    sessions_for_cmd.schedule_folder_reconcile(Arc::clone(&ui_for_cmd));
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
                    ui_for_cmd.emit_registry_changed();
                }
            }
            CommandLogEvent::PromptShown => {}
        }
    });

    let registry_for_exit = Arc::clone(&state.registry);
    let sessions_for_exit = Arc::clone(&state.sessions);
    let ui_for_exit = Arc::clone(ui);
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
        ui_for_exit.emit_registry_changed();
    });

    let response = state
        .panes
        .spawn_with_hooks(request, sink, runtime, Some(command_sink), Some(exit_sink))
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
    ui.emit_registry_changed();

    Ok(response)
}
pub fn pane_write(state: &AppState, pane_id: String, data: String) -> Result<(), String> {
    write_pane_input(
        &state.panes,
        &state.registry,
        &state.input_buffers,
        &pane_id,
        &data,
    )
}
pub fn pane_resize(
    state: &AppState,
    pane_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let host = state.panes.get(&pane_id).map_err(|err| err.to_string())?;
    host.request_resize(PaneSize::clamped(cols, rows));
    Ok(())
}
pub fn pane_ack_output(
    state: &AppState,
    pane_id: String,
    bytes: usize,
) -> Result<(), String> {
    let host = state.panes.get(&pane_id).map_err(|err| err.to_string())?;
    host.ack_output(bytes);
    Ok(())
}
pub fn pane_close(state: &AppState, pane_id: String) -> Result<bool, String> {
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
pub fn pane_read_screen(
    state: &AppState,
    pane_id: String,
    last_lines: Option<usize>,
) -> Result<Vec<String>, String> {
    let host = state.panes.get(&pane_id).map_err(|err| err.to_string())?;
    Ok(host.read_screen(last_lines.unwrap_or(50)))
}

// -----------------------------------------------------------------------------
// Agent detection & Stop Process commands (Phase 3)
// -----------------------------------------------------------------------------
pub fn agents_manifests(state: &AppState) -> Vec<AgentManifest> {
    state.monitor.bundled_manifests()
}
pub fn agent_explain(state: &AppState, pane_id: String) -> Option<AgentExplanation> {
    state.monitor.explain(&pane_id)
}
pub fn agent_mark_seen(state: &AppState, pane_id: String) -> SessionStatePayload {
    state.monitor.mark_seen(&pane_id)
}
pub fn notification_test(state: &AppState) {
    state.notifications.show_test();
}
pub fn agent_focus_next_blocked(state: &AppState) -> SessionStatePayload {
    state.sessions.mutate(|m| {
        let focused = m.focus_next_blocked();
        MutationOutcome {
            changed: focused.is_some(),
            created_id: focused,
            ..MutationOutcome::default()
        }
    })
}
pub fn agent_launch_command(
    state: &AppState,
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
pub fn pane_processes(state: &AppState, pane_id: String) -> Option<StopTargets> {
    state.monitor.stop_targets(&pane_id)
}
pub fn pane_stop_process(
    state: &AppState,
    pane_id: String,
    signal: StopSignal,
) -> Result<StopResult, String> {
    state.monitor.stop_process(&pane_id, signal)
}
pub fn pane_check_alive(state: &AppState, pids: Vec<u32>) -> Vec<u32> {
    state.monitor.check_alive(&pids)
}

// -----------------------------------------------------------------------------
// Session & Layout commands (Phase 2)
// -----------------------------------------------------------------------------
pub fn session_get(state: &AppState) -> SessionStatePayload {
    state.sessions.snapshot()
}
pub fn session_create_section(
    state: &AppState,
    name: String,
    default_folder: Option<String>,
) -> SessionStatePayload {
    state
        .sessions
        .mutate(|m| m.create_section(&name, default_folder.as_deref()))
}
pub fn session_rename_section(
    state: &AppState,
    section_id: String,
    name: String,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.rename_section(&section_id, &name),
        ..MutationOutcome::default()
    })
}
pub fn session_set_section_folder(
    state: &AppState,
    section_id: String,
    folder: String,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.set_section_default_folder(&section_id, &folder),
        ..MutationOutcome::default()
    })
}
pub fn session_remove_section(
    state: &AppState,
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
    close_removed_panes(state, &payload);
    payload
}
pub fn session_focus_section(state: &AppState, section_id: String) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.focus_section(&section_id),
        ..MutationOutcome::default()
    })
}
pub fn session_focus_section_offset(state: &AppState, delta: isize) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.focus_section_offset(delta).is_some(),
        ..MutationOutcome::default()
    })
}
pub fn session_set_section_collapsed(
    state: &AppState,
    section_id: String,
    collapsed: bool,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.set_section_collapsed(&section_id, collapsed),
        ..MutationOutcome::default()
    })
}
pub fn session_add_tab(
    state: &AppState,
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
pub fn session_close_tab(state: &AppState, tab_id: String) -> SessionStatePayload {
    let payload = state.sessions.mutate(|m| m.close_tab(&tab_id));
    close_removed_panes(state, &payload);
    payload
}
pub fn session_select_tab(state: &AppState, tab_id: String) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.select_tab(&tab_id),
        ..MutationOutcome::default()
    })
}
pub fn session_select_tab_offset(state: &AppState, delta: isize) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.select_tab_offset(delta).is_some(),
        ..MutationOutcome::default()
    })
}
pub fn session_select_tab_index(state: &AppState, index: usize) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.select_tab_index(index).is_some(),
        ..MutationOutcome::default()
    })
}
pub fn session_rename_tab(
    state: &AppState,
    tab_id: String,
    title: Option<String>,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.rename_tab(&tab_id, title.as_deref()),
        ..MutationOutcome::default()
    })
}
pub fn session_move_tab(
    state: &AppState,
    tab_id: String,
    target_section_id: String,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.move_tab(&tab_id, &target_section_id),
        ..MutationOutcome::default()
    })
}
pub fn session_split_pane(
    state: &AppState,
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
pub fn session_close_pane(state: &AppState, pane_id: String) -> SessionStatePayload {
    let payload = state.sessions.mutate(|m| m.close_pane(&pane_id));
    close_removed_panes(state, &payload);
    payload
}
pub fn session_focus_pane(state: &AppState, pane_id: String) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.focus_pane(&pane_id),
        ..MutationOutcome::default()
    })
}
pub fn session_focus_pane_direction(
    state: &AppState,
    direction: Direction,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.focus_pane_direction(direction).is_some(),
        ..MutationOutcome::default()
    })
}
pub fn session_toggle_zoom(state: &AppState, pane_id: String) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.toggle_zoom(&pane_id),
        ..MutationOutcome::default()
    })
}
pub fn session_set_ratio(
    state: &AppState,
    split_id: String,
    ratio: f64,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.set_ratio(&split_id, ratio),
        ..MutationOutcome::default()
    })
}
pub fn session_update_pane(
    state: &AppState,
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
pub fn session_set_layout(
    state: &AppState,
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
pub fn session_fill_slot(
    state: &AppState,
    tab_id: String,
    slot: usize,
    pane_id: String,
) -> SessionStatePayload {
    state.sessions.mutate(|m| MutationOutcome {
        changed: m.fill_slot(&tab_id, slot, &pane_id),
        ..MutationOutcome::default()
    })
}
pub fn session_create_pane_in_slot(
    state: &AppState,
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
pub fn session_clear_slot(
    state: &AppState,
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
pub fn session_expand_session(
    state: &AppState,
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
pub fn session_arrange_grid(
    state: &AppState,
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
pub fn session_toggle_sidebar(state: &AppState) -> SessionStatePayload {
    state.sessions.mutate(|m| {
        m.toggle_sidebar();
        MutationOutcome {
            changed: true,
            ..MutationOutcome::default()
        }
    })
}
pub fn session_toggle_inspector(state: &AppState) -> SessionStatePayload {
    state.sessions.mutate(|m| {
        m.toggle_inspector();
        MutationOutcome {
            changed: true,
            ..MutationOutcome::default()
        }
    })
}

/// Runs AtlasTerm: creates the native main window, menu bar and tray icon, starts the
/// background services and blocks in the Win32 message loop until the app quits.
pub fn run() {
    let code = shell_window::run(AppState::default());
    std::process::exit(code);
}

/// Stops background services, persists state and closes every pane. Runs once when the app
/// quits (window closed without keep-in-tray, *Quit AtlasTerm*, or File > Exit).
pub fn graceful_shutdown(state: &AppState) {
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
