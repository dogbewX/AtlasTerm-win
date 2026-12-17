//! Tauri commands for managed git worktrees. All logic lives in [`WorktreeService`]; git runs
//! on a blocking worker thread so the UI thread never waits on `git.exe`.

use std::sync::Arc;

use atlasterm_core::git::GitStatus;
use tauri::{AppHandle, Emitter, State};

use crate::registry_commands::ResumePaneCommandEvent;
use crate::session_manager::{SessionManager, SessionStatePayload};
use crate::worktree_service::{
    worktree_error_string, BootstrapPreview, CreateWorktreeRequest, CreateWorktreeResponse,
    OpenWorktreeResponse, RemoveWorktreeResponse, WorktreeListEntry, WorktreeService,
};
use crate::AppState;

/// Builds the production service: auto-commands go out as `"resume-pane-command"` and removed
/// panes are closed through the shared pane bookkeeping.
pub(crate) fn app_worktree_service(state: &AppState, app: AppHandle) -> WorktreeService {
    let panes = Arc::clone(&state.panes);
    let monitor = Arc::clone(&state.monitor);
    let input_buffers = Arc::clone(&state.input_buffers);
    WorktreeService::windows(Arc::new(move |pane_id: &str, command: &str| {
        let _ = app.emit(
            "resume-pane-command",
            ResumePaneCommandEvent {
                pane_id: pane_id.to_string(),
                command: command.to_string(),
            },
        );
    }))
    .with_pane_closer(Arc::new(move |ids: &[String]| {
        crate::close_removed_pane_ids(&panes, &monitor, &input_buffers, ids);
    }))
    .with_manifests(state.monitor.bundled_manifests())
}

async fn run_blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("conflict: worktree task failed: {e}"))?
}

fn emit_session(app: &AppHandle, payload: &SessionStatePayload) {
    let _ = app.emit("session-updated", payload.clone());
}

#[tauri::command]
pub async fn worktree_status(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<Option<GitStatus>, String> {
    let service = app_worktree_service(&state, app);
    run_blocking(move || Ok(service.status(&path))).await
}

#[tauri::command]
pub async fn worktree_list(
    app: AppHandle,
    state: State<'_, AppState>,
    repo: String,
) -> Result<Vec<WorktreeListEntry>, String> {
    let service = app_worktree_service(&state, app);
    let sessions: Arc<SessionManager> = Arc::clone(&state.sessions);
    run_blocking(move || {
        service
            .list(&sessions, &repo)
            .map_err(|e| worktree_error_string(&e))
    })
    .await
}

#[tauri::command]
pub async fn worktree_bootstrap_preview(
    app: AppHandle,
    state: State<'_, AppState>,
    repo: String,
    branch: String,
    location: Option<String>,
) -> Result<BootstrapPreview, String> {
    let service = app_worktree_service(&state, app);
    run_blocking(move || {
        service
            .bootstrap_preview(&repo, &branch, location.as_deref())
            .map_err(|e| worktree_error_string(&e))
    })
    .await
}

#[tauri::command]
pub async fn worktree_create(
    app: AppHandle,
    state: State<'_, AppState>,
    request: CreateWorktreeRequest,
) -> Result<CreateWorktreeResponse, String> {
    let service = app_worktree_service(&state, app.clone());
    let sessions = Arc::clone(&state.sessions);
    let response = run_blocking(move || {
        service
            .create(&sessions, request)
            .map_err(|e| worktree_error_string(&e))
    })
    .await?;
    emit_session(&app, &response.payload);
    Ok(response)
}

#[tauri::command]
pub async fn worktree_open(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    label: Option<String>,
) -> Result<OpenWorktreeResponse, String> {
    let service = app_worktree_service(&state, app.clone());
    let sessions = Arc::clone(&state.sessions);
    let response = run_blocking(move || {
        service
            .open(&sessions, &path, label.as_deref())
            .map_err(|e| worktree_error_string(&e))
    })
    .await?;
    emit_session(&app, &response.payload);
    Ok(response)
}

#[tauri::command]
pub async fn worktree_remove(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<String>,
    section_id: Option<String>,
    force: bool,
) -> Result<RemoveWorktreeResponse, String> {
    let target = section_id
        .filter(|s| !s.trim().is_empty())
        .or(path.filter(|s| !s.trim().is_empty()))
        .ok_or_else(|| "invalid_params: path or sectionId is required".to_string())?;
    let service = app_worktree_service(&state, app.clone());
    let sessions = Arc::clone(&state.sessions);
    let response = run_blocking(move || {
        service
            .remove(&sessions, &target, force)
            .map_err(|e| worktree_error_string(&e))
    })
    .await?;
    emit_session(&app, &response.payload);
    let _ = app.emit("registry-changed", ());
    Ok(response)
}

#[tauri::command]
pub async fn worktree_reveal(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<(), String> {
    let service = app_worktree_service(&state, app);
    run_blocking(move || service.reveal(&path).map_err(|e| worktree_error_string(&e))).await
}

/// Types the section's recorded `setup` command (plus Enter) into its focused pane.
#[tauri::command]
pub fn worktree_rerun_setup(state: State<'_, AppState>, section_id: String) -> Result<(), String> {
    let session = state.sessions.snapshot().session;
    let section = session
        .workspaces
        .iter()
        .find(|w| w.id == section_id)
        .ok_or_else(|| format!("not_found: section {section_id}"))?;
    let setup = section
        .worktree_bootstrap
        .as_ref()
        .and_then(|b| b.setup.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "not_found: no setup command recorded for this section".to_string())?;
    let pane_id = section
        .selected_tab_id
        .as_deref()
        .and_then(|tid| section.tabs.iter().find(|t| t.id == tid))
        .or_else(|| section.tabs.first())
        .and_then(|t| {
            t.focused_pane_id
                .clone()
                .or_else(|| t.layout.panes().first().map(|p| p.id.clone()))
        })
        .ok_or_else(|| "not_found: section has no pane".to_string())?;
    crate::write_pane_input(
        &state.panes,
        &state.registry,
        &state.input_buffers,
        &pane_id,
        &format!("{setup}\r"),
    )
}
