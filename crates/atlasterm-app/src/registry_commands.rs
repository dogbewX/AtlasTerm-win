//! Phase 4 shell services: command log, saved commands, session registry, resume, and the
//! Sessions window hook. Called in-process by the native shell.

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

use crate::api_host::{emit_json, UiEventSink};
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

pub fn commands_for_pane(
    state: &AppState,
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
pub fn commands_search(
    state: &AppState,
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
pub fn registry_ranked_commands(
    state: &AppState,
    limit: Option<usize>,
    matching: Option<String>,
) -> Vec<RankedCommand> {
    state
        .registry
        .command_log()
        .ranked_unique_commands(limit.unwrap_or(10), matching.as_deref())
}
pub fn saved_commands_list(
    state: &AppState,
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
pub fn saved_command_save(
    ui: &dyn UiEventSink,
    state: &AppState,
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
    ui.emit_registry_changed();
    saved
}
pub fn saved_command_delete(ui: &dyn UiEventSink, state: &AppState, id: String) -> bool {
    let deleted = state.registry.saved_commands().delete(&id);
    if deleted {
        ui.emit_registry_changed();
    }
    deleted
}
pub fn saved_command_delete_by_source(
    ui: &dyn UiEventSink,
    state: &AppState,
    source_command_id: i64,
) -> usize {
    let count = state
        .registry
        .saved_commands()
        .delete_by_source_command_id(source_command_id);
    if count > 0 {
        ui.emit_registry_changed();
    }
    count
}
pub fn saved_command_move(
    ui: &dyn UiEventSink,
    state: &AppState,
    id: String,
    scope: SavedCommandScope,
    owner: Option<String>,
) -> Option<SavedCommand> {
    let moved = state.registry.saved_commands().move_scope(&id, scope, owner);
    if moved.is_some() {
        ui.emit_registry_changed();
    }
    moved
}
pub fn saved_command_reorder(ui: &dyn UiEventSink, state: &AppState, ids: Vec<String>) {
    state.registry.saved_commands().reorder(&ids);
    ui.emit_registry_changed();
}
pub fn saved_command_run(
    state: &AppState,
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
pub fn selection_to_command(selection: String) -> SelectionToCommandPayload {
    let text = SelectionToCommand::strip(&selection);
    let default_name = SelectionToCommand::default_name(&text);
    SelectionToCommandPayload { text, default_name }
}
pub fn section_saved_command_count(state: &AppState, section_id: String) -> usize {
    state.registry.saved_commands().count_section(&section_id)
}
pub fn session_set_section_logging_disabled(
    ui: &dyn UiEventSink,
    state: &AppState,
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
    ui.emit_session_updated(&payload);
    ui.emit_registry_changed();
    payload
}
pub fn registry_list_sessions(
    state: &AppState,
    query: Option<SessionQuery>,
) -> Vec<SessionRecord> {
    state.registry.list(&query.unwrap_or_default())
}
pub fn registry_recent_sessions(
    state: &AppState,
    limit: Option<usize>,
) -> Vec<SessionRecord> {
    state.registry.recent_resumable(limit.unwrap_or(5))
}
pub fn registry_pane_session(
    state: &AppState,
    pane_id: String,
) -> Option<SessionRecord> {
    let id = state
        .registry
        .agent_session_for_pane(&pane_id)
        .or_else(|| state.registry.shell_session_for_pane(&pane_id))?;
    state.registry.get(&id)
}
pub fn registry_rename_session(
    ui: &dyn UiEventSink,
    state: &AppState,
    id: String,
    title: String,
) -> Option<SessionRecord> {
    let updated = state.registry.rename(&id, &title);
    if updated.is_some() {
        ui.emit_registry_changed();
    }
    updated
}
pub fn registry_relocate_session(
    ui: &dyn UiEventSink,
    state: &AppState,
    id: String,
    root: String,
) -> Option<SessionRecord> {
    let updated = state.registry.relocate(&id, &root);
    if updated.is_some() {
        ui.emit_registry_changed();
    }
    updated
}
pub fn registry_forget_session(ui: &dyn UiEventSink, state: &AppState, id: String) -> bool {
    let removed = state.registry.forget(&id);
    if removed {
        ui.emit_registry_changed();
    }
    removed
}
pub fn registry_resume_session(
    ui: &dyn UiEventSink,
    state: &AppState,
    id: String,
    pick_target: Option<PickSlotTarget>,
) -> Result<ResumeSessionResponse, String> {
    resume_session(
        &state.sessions,
        &state.registry,
        &state.pending_shell_resumes,
        &id,
        pick_target,
        Some(ui),
    )
}

/// Shared history-session resume helper used by both the `registry_resume_session` shell action
/// and `ApiHost`'s `SessionResumer` implementation.
pub fn resume_session(
    sessions: &SessionManager,
    registry: &SessionRegistry,
    pending_shell_resumes: &Mutex<HashMap<String, String>>,
    id: &str,
    pick_target: Option<PickSlotTarget>,
    ui: Option<&dyn UiEventSink>,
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
                    if let Some(ui) = ui {
                        ui.emit_session_updated(&payload);
                        focus_main_window(ui);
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
        if let Some(ui) = ui {
            ui.emit_session_updated(&payload);
            ui.emit_registry_changed();
            if let (Some(pid), Some(cmd)) = (&new_pane_id, &resume_line) {
                ui.emit_resume_pane_command(pid, cmd);
            }
            focus_main_window(ui);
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
            if let Some(ui) = ui {
                ui.emit_session_updated(&payload);
                focus_main_window(ui);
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
            if let Some(ui) = ui {
                ui.emit_session_updated(&payload);
                ui.emit_registry_changed();
                if let (Some(pid), Some(cmd)) = (&new_pane_id, &resume_line) {
                    ui.emit_resume_pane_command(pid, cmd);
                }
                focus_main_window(ui);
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
            if let Some(ui) = ui {
                ui.emit_session_updated(&payload);
                ui.emit_registry_changed();
                if let (Some(pid), Some(cmd)) = (&new_pane_id, &resume_line) {
                    ui.emit_resume_pane_command(pid, cmd);
                }
                focus_main_window(ui);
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

fn focus_main_window(ui: &dyn UiEventSink) {
    ui.emit_event("focus-main-window", serde_json::Value::Null);
}

/// Opens (or focuses) the Sessions window. The native Sessions window is not built yet
/// (#046), so this forwards the request to the shell as a `sessions-window-params` event; the
/// shell treats it as a placeholder hook and never crashes on it.
pub fn open_sessions_window(
    ui: &dyn UiEventSink,
    params: Option<SessionsWindowParams>,
) -> Result<(), String> {
    let p = params.unwrap_or_default();
    emit_json(ui, "sessions-window-params", &p);
    Ok(())
}
