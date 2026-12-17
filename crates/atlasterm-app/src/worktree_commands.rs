//! Managed git worktree actions for the native shell. All logic lives in [`WorktreeService`].
//! These calls run `git.exe` synchronously, so the shell invokes them from a worker thread and
//! the UI thread never waits on git.

use std::sync::Arc;

use atlasterm_core::git::GitStatus;

use crate::api_host::UiEventSink;
use crate::session_manager::SessionManager;
use crate::worktree_service::{
    worktree_error_string, BootstrapPreview, CreateWorktreeRequest, CreateWorktreeResponse,
    OpenWorktreeResponse, RemoveWorktreeResponse, WorktreeListEntry, WorktreeService,
};
use crate::AppState;

/// Builds the production service: auto-commands go out as resume-pane commands and removed
/// panes are closed through the shared pane bookkeeping.
pub(crate) fn app_worktree_service(state: &AppState, ui: Arc<dyn UiEventSink>) -> WorktreeService {
    let panes = Arc::clone(&state.panes);
    let monitor = Arc::clone(&state.monitor);
    let input_buffers = Arc::clone(&state.input_buffers);
    WorktreeService::windows(Arc::new(move |pane_id: &str, command: &str| {
        ui.emit_resume_pane_command(pane_id, command);
    }))
    .with_pane_closer(Arc::new(move |ids: &[String]| {
        crate::close_removed_pane_ids(&panes, &monitor, &input_buffers, ids);
    }))
    .with_manifests(state.monitor.bundled_manifests())
}

pub fn worktree_status(
    ui: Arc<dyn UiEventSink>,
    state: &AppState,
    path: String,
) -> Result<Option<GitStatus>, String> {
    Ok(app_worktree_service(state, ui).status(&path))
}

pub fn worktree_list(
    ui: Arc<dyn UiEventSink>,
    state: &AppState,
    repo: String,
) -> Result<Vec<WorktreeListEntry>, String> {
    let sessions: Arc<SessionManager> = Arc::clone(&state.sessions);
    app_worktree_service(state, ui)
        .list(&sessions, &repo)
        .map_err(|e| worktree_error_string(&e))
}

pub fn worktree_bootstrap_preview(
    ui: Arc<dyn UiEventSink>,
    state: &AppState,
    repo: String,
    branch: String,
    location: Option<String>,
) -> Result<BootstrapPreview, String> {
    app_worktree_service(state, ui)
        .bootstrap_preview(&repo, &branch, location.as_deref())
        .map_err(|e| worktree_error_string(&e))
}

pub fn worktree_create(
    ui: Arc<dyn UiEventSink>,
    state: &AppState,
    request: CreateWorktreeRequest,
) -> Result<CreateWorktreeResponse, String> {
    let response = app_worktree_service(state, Arc::clone(&ui))
        .create(&state.sessions, request)
        .map_err(|e| worktree_error_string(&e))?;
    ui.emit_session_updated(&response.payload);
    Ok(response)
}

pub fn worktree_open(
    ui: Arc<dyn UiEventSink>,
    state: &AppState,
    path: String,
    label: Option<String>,
) -> Result<OpenWorktreeResponse, String> {
    let response = app_worktree_service(state, Arc::clone(&ui))
        .open(&state.sessions, &path, label.as_deref())
        .map_err(|e| worktree_error_string(&e))?;
    ui.emit_session_updated(&response.payload);
    Ok(response)
}

pub fn worktree_remove(
    ui: Arc<dyn UiEventSink>,
    state: &AppState,
    path: Option<String>,
    section_id: Option<String>,
    force: bool,
) -> Result<RemoveWorktreeResponse, String> {
    let target = section_id
        .filter(|s| !s.trim().is_empty())
        .or(path.filter(|s| !s.trim().is_empty()))
        .ok_or_else(|| "invalid_params: path or sectionId is required".to_string())?;
    let response = app_worktree_service(state, Arc::clone(&ui))
        .remove(&state.sessions, &target, force)
        .map_err(|e| worktree_error_string(&e))?;
    ui.emit_session_updated(&response.payload);
    ui.emit_registry_changed();
    Ok(response)
}

pub fn worktree_reveal(ui: Arc<dyn UiEventSink>, state: &AppState, path: String) -> Result<(), String> {
    app_worktree_service(state, ui)
        .reveal(&path)
        .map_err(|e| worktree_error_string(&e))
}

/// Types the section's recorded `setup` command (plus Enter) into its focused pane.
pub fn worktree_rerun_setup(state: &AppState, section_id: String) -> Result<(), String> {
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
