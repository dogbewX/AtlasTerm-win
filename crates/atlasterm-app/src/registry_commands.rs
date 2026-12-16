//! Phase 4 Tauri commands: command log, saved commands, session registry, resume, and Sessions window.

use atlasterm_core::agents::{format_command, ShellQuotingStyle};
use atlasterm_core::command_log::SelectionToCommand;
use atlasterm_core::registry::{
    unix_now_secs, RankedCommand, ResumeTarget, ResumeTargetResolver, SavedCommand,
    SavedCommandScope, SessionQuery, SessionRecord, SessionRegistry, ShellCommandRecord,
    ShellCommandWithSession,
};
use atlasterm_core::session::MutationOutcome;
use atlasterm_core::terminal::ShellKind;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State, Theme, WebviewUrl, WebviewWindowBuilder};

use crate::session_manager::{SessionManager, SessionStatePayload};
use crate::AppState;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneCommandsPayload {
    pub session_id: Option<String>,
    pub logging_disabled: bool,
    pub commands: Vec<ShellCommandRecord>,
    pub recent_unique: Vec<ShellCommandRecord>,
    pub saved_source_ids: Vec<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCommandInput {
    pub id: Option<String>,
    pub scope: SavedCommandScope,
    pub owner: Option<String>,
    pub name: String,
    pub text: String,
    pub source_command_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionToCommandPayload {
    pub text: String,
    pub default_name: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickSlotTarget {
    pub section_id: String,
    pub tab_id: String,
    pub slot: usize,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionsWindowParams {
    pub tab: Option<String>,
    pub search: Option<String>,
    pub session_id: Option<String>,
    pub pick_target: Option<PickSlotTarget>,
    pub theme: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeSessionResponse {
    pub target: ResumeTarget,
    pub session_payload: Option<SessionStatePayload>,
    pub pane_id: Option<String>,
    pub resume_line: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResumePaneCommandEvent {
    pub(crate) pane_id: String,
    pub(crate) command: String,
}

#[tauri::command]
pub fn commands_for_pane(
    state: State<'_, AppState>,
    pane_id: String,
    limit: Option<usize>,
    matching: Option<String>,
) -> PaneCommandsPayload {
    let snapshot = state.sessions.snapshot();
    let logging_disabled = snapshot
        .session
        .workspace_for_pane(&pane_id)
        .is_some_and(|w| w.logging_disabled);

    let session_id = state
        .registry
        .shell_session_for_pane(&pane_id)
        .or_else(|| {
            state
                .registry
                .latest_shell_for_pane(&pane_id)
                .map(|r| r.id)
        })
        .or_else(|| state.registry.primary_session_for_pane(&pane_id));

    let Some(session_id) = session_id else {
        return PaneCommandsPayload {
            session_id: None,
            logging_disabled,
            commands: Vec::new(),
            recent_unique: Vec::new(),
            saved_source_ids: Vec::new(),
        };
    };

    let lim = limit.unwrap_or(20);
    let commands =
        state
            .registry
            .command_log()
            .commands(&session_id, lim, None, matching.as_deref());
    let recent_unique = state
        .registry
        .command_log()
        .recent_unique_commands(&session_id, 20);
    let saved_ids: HashSet<i64> = state
        .registry
        .saved_commands()
        .saved_ids_for_session(&session_id);
    let mut saved_source_ids: Vec<i64> = saved_ids.into_iter().collect();
    saved_source_ids.sort_unstable();

    PaneCommandsPayload {
        session_id: Some(session_id),
        logging_disabled,
        commands,
        recent_unique,
        saved_source_ids,
    }
}

#[tauri::command]
pub fn commands_search(
    state: State<'_, AppState>,
    text: String,
    limit: Option<usize>,
    session_id: Option<String>,
) -> Vec<ShellCommandWithSession> {
    state
        .registry
        .command_log()
        .search_filtered(&text, session_id.as_deref(), limit.unwrap_or(200))
}

/// Global history ranked by run frequency (capped at 10) then recency.
#[tauri::command]
pub fn registry_ranked_commands(
    state: State<'_, AppState>,
    limit: Option<usize>,
    matching: Option<String>,
) -> Vec<RankedCommand> {
    state
        .registry
        .command_log()
        .ranked_unique_commands(limit.unwrap_or(10), matching.as_deref())
}

#[tauri::command]
pub fn saved_commands_list(
    state: State<'_, AppState>,
    pane_id: Option<String>,
    section_id: Option<String>,
    agent_kind: Option<String>,
) -> Vec<SavedCommand> {
    let session_id = pane_id
        .as_deref()
        .and_then(|pid| state.registry.primary_session_for_pane(pid));
    state.registry.saved_commands().list(
        session_id.as_deref(),
        section_id.as_deref(),
        agent_kind.as_deref(),
    )
}

#[tauri::command]
pub fn saved_command_save(
    app: AppHandle,
    state: State<'_, AppState>,
    input: SaveCommandInput,
) -> SavedCommand {
    let saved = state.registry.saved_commands().save(SavedCommand {
        id: input.id.unwrap_or_default(),
        scope: input.scope,
        owner: input.owner,
        name: input.name,
        text: input.text,
        sort: 0,
        created_at: 0.0,
        updated_at: 0.0,
        source_command_id: input.source_command_id,
    });
    let _ = app.emit("registry-changed", ());
    saved
}

#[tauri::command]
pub fn saved_command_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> bool {
    let deleted = state.registry.saved_commands().delete(&id);
    if deleted {
        let _ = app.emit("registry-changed", ());
    }
    deleted
}

#[tauri::command]
pub fn saved_command_delete_by_source(
    app: AppHandle,
    state: State<'_, AppState>,
    source_command_id: i64,
) -> usize {
    let count = state
        .registry
        .saved_commands()
        .delete_by_source_command_id(source_command_id);
    if count > 0 {
        let _ = app.emit("registry-changed", ());
    }
    count
}

#[tauri::command]
pub fn saved_command_move(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    scope: SavedCommandScope,
    owner: Option<String>,
) -> Option<SavedCommand> {
    let moved = state.registry.saved_commands().move_scope(&id, scope, owner);
    if moved.is_some() {
        let _ = app.emit("registry-changed", ());
    }
    moved
}

#[tauri::command]
pub fn saved_command_reorder(app: AppHandle, state: State<'_, AppState>, ids: Vec<String>) {
    state.registry.saved_commands().reorder(&ids);
    let _ = app.emit("registry-changed", ());
}

#[tauri::command]
pub fn saved_command_run(
    state: State<'_, AppState>,
    pane_id: String,
    text: String,
    enter: bool,
) -> Result<(), String> {
    let host = state.panes.get(&pane_id).map_err(|err| err.to_string())?;
    let payload = if enter {
        format!("{text}\r")
    } else {
        text
    };
    host.write(payload.as_bytes()).map_err(|err| err.to_string())
}

#[tauri::command]
pub fn selection_to_command(selection: String) -> SelectionToCommandPayload {
    let text = SelectionToCommand::strip(&selection);
    let default_name = SelectionToCommand::default_name(&text);
    SelectionToCommandPayload { text, default_name }
}

#[tauri::command]
pub fn section_saved_command_count(state: State<'_, AppState>, section_id: String) -> usize {
    state.registry.saved_commands().count_section(&section_id)
}

#[tauri::command]
pub fn session_set_section_logging_disabled(
    app: AppHandle,
    state: State<'_, AppState>,
    section_id: String,
    disabled: bool,
) -> SessionStatePayload {
    let payload = state.sessions.mutate(|m| MutationOutcome {
        changed: m.set_section_logging_disabled(&section_id, disabled),
        ..MutationOutcome::default()
    });
    // Also update open shell sessions belonging to panes in this section.
    if let Some(ws) = payload.session.workspaces.iter().find(|w| w.id == section_id) {
        for tab in &ws.tabs {
            for pane in tab.layout.panes() {
                if let Some(sess_id) = state.registry.shell_session_for_pane(&pane.id) {
                    state.registry.set_logging_disabled(&sess_id, disabled);
                }
            }
        }
    }
    let _ = app.emit("session-updated", payload.clone());
    let _ = app.emit("registry-changed", ());
    payload
}

#[tauri::command]
pub fn registry_list_sessions(
    state: State<'_, AppState>,
    query: Option<SessionQuery>,
) -> Vec<SessionRecord> {
    state.registry.list(&query.unwrap_or_default())
}

#[tauri::command]
pub fn registry_recent_sessions(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Vec<SessionRecord> {
    state.registry.recent_resumable(limit.unwrap_or(5))
}

#[tauri::command]
pub fn registry_pane_session(
    state: State<'_, AppState>,
    pane_id: String,
) -> Option<SessionRecord> {
    let id = state
        .registry
        .agent_session_for_pane(&pane_id)
        .or_else(|| state.registry.shell_session_for_pane(&pane_id))?;
    state.registry.get(&id)
}

#[tauri::command]
pub fn registry_rename_session(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    title: String,
) -> Option<SessionRecord> {
    let updated = state.registry.rename(&id, &title);
    if updated.is_some() {
        let _ = app.emit("registry-changed", ());
    }
    updated
}

#[tauri::command]
pub fn registry_relocate_session(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    root: String,
) -> Option<SessionRecord> {
    let updated = state.registry.relocate(&id, &root);
    if updated.is_some() {
        let _ = app.emit("registry-changed", ());
    }
    updated
}

#[tauri::command]
pub fn registry_forget_session(app: AppHandle, state: State<'_, AppState>, id: String) -> bool {
    let removed = state.registry.forget(&id);
    if removed {
        let _ = app.emit("registry-changed", ());
    }
    removed
}

#[tauri::command]
pub fn registry_resume_session(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    pick_target: Option<PickSlotTarget>,
) -> Result<ResumeSessionResponse, String> {
    resume_session(
        &state.sessions,
        &state.registry,
        &state.pending_shell_resumes,
        &id,
        pick_target,
        Some(&app),
    )
}

/// Shared history-session resume helper used by both the `registry_resume_session` Tauri command
/// and `ApiHost`'s `SessionResumer` implementation.
pub fn resume_session(
    sessions: &SessionManager,
    registry: &SessionRegistry,
    pending_shell_resumes: &Mutex<HashMap<String, String>>,
    id: &str,
    pick_target: Option<PickSlotTarget>,
    app: Option<&AppHandle>,
) -> Result<ResumeSessionResponse, String> {
    let record = registry
        .get(id)
        .ok_or_else(|| format!("session '{id}' not found"))?;

    if !record.is_resumable() && !record.is_open() {
        return Err(format!(
            "Not resumable — install the {} integration in Settings -> Agents",
            record.agent_kind
        ));
    }

    let snapshot = sessions.snapshot();
    let default_shell_kind = sessions
        .available_shells()
        .into_iter()
        .find(|s| s.is_default)
        .map(|s| s.kind)
        .unwrap_or(ShellKind::WindowsPowerShell);

    let resume_line = if record.is_shell() {
        None
    } else {
        record
            .resume_command
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(|argv| format_command(argv, ShellQuotingStyle::from(default_shell_kind)))
    };

    // Slot pick mode: place into the requested empty grid slot.
    if let Some(pick) = pick_target {
        if record.is_open() {
            if let Some(existing_pane_id) = record.pane_public_id.as_deref() {
                if snapshot.session.find_pane(existing_pane_id).is_some() {
                    let payload = sessions.mutate(|m| MutationOutcome {
                        changed: m.fill_slot(&pick.tab_id, pick.slot, existing_pane_id),
                        ..MutationOutcome::default()
                    });
                    if let Some(app) = app {
                        let _ = app.emit("session-updated", payload.clone());
                        focus_main_window(app);
                    }
                    return Ok(ResumeSessionResponse {
                        target: ResumeTarget::FocusPane {
                            pane_id: existing_pane_id.to_string(),
                        },
                        session_payload: Some(payload),
                        pane_id: Some(existing_pane_id.to_string()),
                        resume_line: None,
                    });
                }
            }
        }

        let spec = sessions.resolve_shell_spec(None, record.title.clone());
        let cwd = (!record.cwd.trim().is_empty()).then_some(record.cwd.as_str());
        let payload =
            sessions.mutate(|m| m.create_pane_in_slot(&pick.tab_id, pick.slot, cwd, spec));
        let new_pane_id = payload.created_id.clone();
        if let Some(ref pid) = new_pane_id {
            bind_resumed_record(registry, pending_shell_resumes, &record, pid);
        }
        if let Some(app) = app {
            let _ = app.emit("session-updated", payload.clone());
            let _ = app.emit("registry-changed", ());
            if let (Some(pid), Some(cmd)) = (&new_pane_id, &resume_line) {
                let _ = app.emit(
                    "resume-pane-command",
                    ResumePaneCommandEvent {
                        pane_id: pid.clone(),
                        command: cmd.clone(),
                    },
                );
            }
            focus_main_window(app);
        }
        return Ok(ResumeSessionResponse {
            target: ResumeTarget::NewTab {
                workspace_id: pick.section_id,
            },
            session_payload: Some(payload),
            pane_id: new_pane_id,
            resume_line,
        });
    }

    let target = ResumeTargetResolver::resolve(&record, &snapshot.session, |path| {
        Path::new(path).is_dir()
    });

    match target.clone() {
        ResumeTarget::FocusPane { pane_id } => {
            let payload = sessions.mutate(|m| MutationOutcome {
                changed: m.focus_pane(&pane_id),
                ..MutationOutcome::default()
            });
            if let Some(app) = app {
                let _ = app.emit("session-updated", payload.clone());
                focus_main_window(app);
            }
            Ok(ResumeSessionResponse {
                target: ResumeTarget::FocusPane {
                    pane_id: pane_id.clone(),
                },
                session_payload: Some(payload),
                pane_id: Some(pane_id),
                resume_line: None,
            })
        }
        ResumeTarget::NewTab { workspace_id } => {
            let spec = sessions.resolve_shell_spec(None, record.title.clone());
            let cwd = (!record.cwd.trim().is_empty()).then_some(record.cwd.as_str());
            let payload = sessions.mutate(|m| m.add_tab(Some(&workspace_id), cwd, spec));
            let new_pane_id = payload.secondary_id.clone();
            if let Some(ref pid) = new_pane_id {
                bind_resumed_record(registry, pending_shell_resumes, &record, pid);
            }
            if let Some(app) = app {
                let _ = app.emit("session-updated", payload.clone());
                let _ = app.emit("registry-changed", ());
                if let (Some(pid), Some(cmd)) = (&new_pane_id, &resume_line) {
                    let _ = app.emit(
                        "resume-pane-command",
                        ResumePaneCommandEvent {
                            pane_id: pid.clone(),
                            command: cmd.clone(),
                        },
                    );
                }
                focus_main_window(app);
            }
            Ok(ResumeSessionResponse {
                target: ResumeTarget::NewTab { workspace_id },
                session_payload: Some(payload),
                pane_id: new_pane_id,
                resume_line,
            })
        }
        ResumeTarget::NewWorkspace { root } => {
            let ws_name = if !record.workspace_name.trim().is_empty() {
                record.workspace_name.clone()
            } else {
                atlasterm_core::git::path_leaf_name(&root)
            };
            let created_sec = sessions.mutate(|m| m.create_section(&ws_name, Some(&root)));
            let section_id = created_sec.created_id.clone();
            let spec = sessions.resolve_shell_spec(None, record.title.clone());
            let cwd = if !record.cwd.trim().is_empty() {
                record.cwd.as_str()
            } else {
                &root
            };
            let payload = sessions.mutate(|m| m.add_tab(section_id.as_deref(), Some(cwd), spec));
            let new_pane_id = payload.secondary_id.clone();
            if let Some(ref pid) = new_pane_id {
                bind_resumed_record(registry, pending_shell_resumes, &record, pid);
            }
            if let Some(app) = app {
                let _ = app.emit("session-updated", payload.clone());
                let _ = app.emit("registry-changed", ());
                if let (Some(pid), Some(cmd)) = (&new_pane_id, &resume_line) {
                    let _ = app.emit(
                        "resume-pane-command",
                        ResumePaneCommandEvent {
                            pane_id: pid.clone(),
                            command: cmd.clone(),
                        },
                    );
                }
                focus_main_window(app);
            }
            Ok(ResumeSessionResponse {
                target: ResumeTarget::NewWorkspace { root },
                session_payload: Some(payload),
                pane_id: new_pane_id,
                resume_line,
            })
        }
        ResumeTarget::MissingRoot { root } => Ok(ResumeSessionResponse {
            target: ResumeTarget::MissingRoot { root },
            session_payload: None,
            pane_id: None,
            resume_line: None,
        }),
    }
}

fn bind_resumed_record(
    registry: &SessionRegistry,
    pending_shell_resumes: &Mutex<HashMap<String, String>>,
    record: &SessionRecord,
    new_pane_id: &str,
) {
    let now = unix_now_secs();
    if record.is_shell() {
        pending_shell_resumes
            .lock()
            .expect("pending_shell_resumes poisoned")
            .insert(new_pane_id.to_string(), record.id.clone());
    } else {
        registry.resumed(&record.id, new_pane_id, Some(new_pane_id), &record.cwd, now);
    }
}

fn focus_main_window(app: &AppHandle) {
    if let Some(main_win) = app.get_webview_window("main") {
        let _ = main_win.unminimize();
        let _ = main_win.set_focus();
    }
}

#[tauri::command]
pub fn open_sessions_window(
    app: AppHandle,
    params: Option<SessionsWindowParams>,
) -> Result<(), String> {
    let p = params.unwrap_or_default();
    if let Some(existing) = app.get_webview_window("sessions") {
        let _ = existing.emit("sessions-window-params", &p);
        let _ = existing.unminimize();
        let _ = existing.set_focus();
        return Ok(());
    }

    let mut qs = vec!["window=sessions".to_string()];
    if let Some(tab) = p.tab.as_deref().filter(|s| !s.is_empty()) {
        qs.push(format!("tab={}", url_encode(tab)));
    }
    if let Some(search) = p.search.as_deref().filter(|s| !s.is_empty()) {
        qs.push(format!("search={}", url_encode(search)));
    }
    if let Some(session_id) = p.session_id.as_deref().filter(|s| !s.is_empty()) {
        qs.push(format!("sessionId={}", url_encode(session_id)));
    }
    if let Some(pick) = &p.pick_target {
        qs.push(format!("pickSectionId={}", url_encode(&pick.section_id)));
        qs.push(format!("pickTabId={}", url_encode(&pick.tab_id)));
        qs.push(format!("pickSlot={}", pick.slot));
    }
    let url = format!("index.html?{}", qs.join("&"));

    let win_theme = match p.theme.as_deref() {
        Some("light") => Theme::Light,
        _ => Theme::Dark,
    };

    WebviewWindowBuilder::new(&app, "sessions", WebviewUrl::App(url.into()))
        .title("AtlasTerm — Sessions")
        .inner_size(1060.0, 680.0)
        .min_inner_size(760.0, 460.0)
        .theme(Some(win_theme))
        .build()
        .map_err(|err| err.to_string())?;

    Ok(())
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
