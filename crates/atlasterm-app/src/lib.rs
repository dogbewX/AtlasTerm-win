//! Tauri v2 desktop backend for AtlasTerm-Win.

pub mod agent_monitor;
pub mod pane_host;
pub mod pty_protocol;
pub mod session_manager;

use agent_monitor::AgentMonitorService;
use atlasterm_core::agents::{
    build_launch_command, AgentExplanation, AgentManifest, ShellQuotingStyle, StopResult,
    StopSignal, StopTargets,
};
use atlasterm_core::session::{Axis, Direction, GridOrientation, MutationOutcome};
use atlasterm_core::terminal::{PaneSize, ShellKind, ShellProfile};
use pane_host::{FrameSink, PaneRegistry, PaneSpawnRequest, PaneSpawnResponse};
use serde::Serialize;
use session_manager::{SessionManager, SessionStatePayload};
use std::sync::Arc;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{Manager, RunEvent, State, Theme, WebviewWindow};

pub struct AppState {
    pub panes: Arc<PaneRegistry>,
    pub sessions: Arc<SessionManager>,
    pub monitor: Arc<AgentMonitorService>,
}

impl Default for AppState {
    fn default() -> Self {
        let panes = Arc::new(PaneRegistry::new());
        let sessions = Arc::new(SessionManager::load_default());
        let monitor = Arc::new(AgentMonitorService::new(
            Arc::clone(&panes),
            Arc::clone(&sessions),
        ));
        Self {
            panes,
            sessions,
            monitor,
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

fn close_removed_panes(state: &AppState, payload: &SessionStatePayload) {
    for pane_id in &payload.closed_pane_ids {
        state.panes.close(pane_id);
        state.monitor.forget_pane(pane_id);
    }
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
fn set_window_theme(window: WebviewWindow, theme: String) -> Result<(), String> {
    let target = match theme.to_ascii_lowercase().as_str() {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    };
    window.set_theme(target).map_err(|err| err.to_string())
}

// -----------------------------------------------------------------------------
// PTY commands
// -----------------------------------------------------------------------------

#[tauri::command]
async fn pane_spawn(
    state: State<'_, AppState>,
    request: PaneSpawnRequest,
    on_event: Channel<InvokeResponseBody>,
) -> Result<PaneSpawnResponse, String> {
    let sink: FrameSink = Arc::new(move |frame| {
        on_event.send(InvokeResponseBody::Raw(frame)).is_ok()
    });
    let runtime = tokio::runtime::Handle::current();
    state
        .panes
        .spawn(request, sink, &runtime)
        .map_err(|err| err.to_string())
}

#[tauri::command]
fn pane_write(state: State<'_, AppState>, pane_id: String, data: String) -> Result<(), String> {
    let host = state.panes.get(&pane_id).map_err(|err| err.to_string())?;
    host.write(data.as_bytes()).map_err(|err| err.to_string())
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
    state.monitor.forget_pane(&pane_id);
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
    Ok(build_launch_command(manifest, ShellQuotingStyle::from(kind)))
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
) -> SessionStatePayload {
    let payload = state
        .sessions
        .mutate(|m| m.remove_section(&section_id, move_tabs_to.as_deref()));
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
            state.monitor.start(app.handle().clone());
            Ok(())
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
        ])
        .build(tauri::generate_context!())
        .expect("error while building AtlasTerm");

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            let state = app_handle.state::<AppState>();
            state.monitor.stop();
            state.sessions.flush();
            state.panes.close_all();
        }
    });
}
