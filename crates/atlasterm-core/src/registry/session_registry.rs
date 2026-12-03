//! Durable SQLite WAL registry of agent and shell sessions (`sessions.db`, specs 16 & 27).

use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

use crate::agents::{bundled_manifests, AgentState};
use crate::command_log::AnsiStripper;
use crate::registry::command_log_store::CommandLogStore;
use crate::registry::migrations::run_migrations;
use crate::registry::saved_command_store::SavedCommandStore;
use crate::registry::types::{
    escape_like, CommandLogLimits, SessionEndReason, SessionQuery, SessionRecord,
    SessionWorkspaceInfo, SHELL_KIND,
};

pub const COALESCE_INTERVAL_SECS: f64 = 5.0;
pub const MAX_TITLE_LENGTH: usize = 120;

const COLUMNS: &str = "id, agent_kind, session_ref, resume_command, launch_command, \
    workspace_name, workspace_root, repo_root, branch_start, branch_last, cwd, \
    pane_public_id, title, summary, started_at, last_active_at, ended_at, \
    last_state, end_reason, times_resumed, resumed_at, logging_disabled";

struct PendingState {
    state: AgentState,
    at: f64,
    branch: Option<String>,
}

struct PendingReport {
    kind: String,
    session_ref: String,
    resume_command: Option<Vec<String>>,
}

#[derive(Default)]
struct TrackingState {
    /// Open agent row per pane_id.
    pane_rows: HashMap<String, String>,
    /// Open shell row per pane_id (kept separate so an agent inside a shell nests).
    shell_rows: HashMap<String, String>,
    awaiting_title: HashSet<String>,
    pending_states: HashMap<String, PendingState>,
    last_state_write: HashMap<String, f64>,
    resumed_bindings: HashMap<String, String>,
    pending_reports: HashMap<String, PendingReport>,
    write_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryLookupError {
    NotFound,
    Ambiguous(Vec<String>),
}

/// Thread-safe session registry owning the shared SQLite WAL connection,
/// [`CommandLogStore`], and [`SavedCommandStore`].
#[derive(Clone)]
pub struct SessionRegistry {
    conn: Arc<Mutex<Connection>>,
    command_log: CommandLogStore,
    saved_commands: SavedCommandStore,
    tracking: Arc<Mutex<TrackingState>>,
}

impl SessionRegistry {
    /// Opens (creating parent directories if needed) a WAL SQLite database and runs v1..v4 migrations.
    pub fn open(path: &Path, limits: CommandLogLimits) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut conn = Connection::open(path)?;
        run_migrations(&mut conn, true)?;
        Ok(Self::from_connection(conn, limits))
    }

    /// Creates an in-memory database (for unit tests).
    pub fn in_memory(limits: CommandLogLimits) -> rusqlite::Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        run_migrations(&mut conn, false)?;
        Ok(Self::from_connection(conn, limits))
    }

    fn from_connection(conn: Connection, limits: CommandLogLimits) -> Self {
        let conn = Arc::new(Mutex::new(conn));
        let command_log = CommandLogStore::new(Arc::clone(&conn), limits, true);
        let saved_commands = SavedCommandStore::new(Arc::clone(&conn));
        Self {
            conn,
            command_log,
            saved_commands,
            tracking: Arc::new(Mutex::new(TrackingState::default())),
        }
    }

    pub fn command_log(&self) -> &CommandLogStore {
        &self.command_log
    }

    pub fn saved_commands(&self) -> &SavedCommandStore {
        &self.saved_commands
    }

    pub fn write_count(&self) -> usize {
        self.tracking.lock().expect("tracking poisoned").write_count
    }

    // -------------------------------------------------------------------------
    // Agent lifecycle events
    // -------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub fn agent_started(
        &self,
        pane_id: &str,
        public_id: Option<&str>,
        kind: &str,
        launch_command: &[String],
        workspace: &SessionWorkspaceInfo,
        cwd: &str,
        at: f64,
    ) -> String {
        let existing = {
            let tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.pane_rows.get(pane_id).cloned()
        };
        if let Some(existing_id) = existing {
            if let Some(rec) = self.fetch(&existing_id) {
                if rec.is_open() {
                    if rec.agent_kind == kind {
                        self.apply_pending_report(pane_id, kind);
                        return existing_id;
                    }
                    self.agent_ended(pane_id, SessionEndReason::Exited, at);
                } else {
                    self.tracking
                        .lock()
                        .expect("tracking poisoned")
                        .pane_rows
                        .remove(pane_id);
                }
            }
        }

        let id = Uuid::new_v4().to_string();
        let launch_json = encode_vec(launch_command);
        let ok = {
            let conn = self.conn.lock().expect("sqlite poisoned");
            conn.execute(
                "INSERT INTO agent_sessions
                 (id, agent_kind, launch_command, workspace_name, workspace_root, repo_root,
                  branch_start, branch_last, cwd, pane_public_id, started_at, last_active_at,
                  last_state, times_resumed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 0)",
                params![
                    id,
                    kind,
                    launch_json,
                    workspace.name,
                    workspace.root,
                    workspace.repo_root,
                    workspace.branch,
                    workspace.branch,
                    cwd,
                    public_id.unwrap_or(pane_id),
                    at,
                    at,
                    state_to_db(AgentState::Unknown)
                ],
            )
            .is_ok()
        };

        if ok {
            let mut tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.write_count += 1;
            tracking.pane_rows.insert(pane_id.to_string(), id.clone());
            tracking.awaiting_title.insert(id.clone());
        }
        self.apply_pending_report(pane_id, kind);
        id
    }

    pub fn session_reported(
        &self,
        pane_id: &str,
        kind: &str,
        session_ref: &str,
        resume_command: Option<Vec<String>>,
    ) {
        let resolved_cmd = resume_command
            .filter(|v| !v.is_empty())
            .or_else(|| {
                bundled_manifests()
                    .ok()?
                    .into_iter()
                    .find(|m| m.id == kind)
                    .and_then(|m| m.resume_command)
                    .map(|tpl| {
                        tpl.into_iter()
                            .map(|tok| {
                                tok.replace("{id}", session_ref)
                                    .replace("{session_id}", session_ref)
                            })
                            .collect::<Vec<_>>()
                    })
            });

        let row_id = {
            let tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.pane_rows.get(pane_id).cloned()
        };
        let Some(row_id) = row_id else {
            self.tracking
                .lock()
                .expect("tracking poisoned")
                .pending_reports
                .insert(
                    pane_id.to_string(),
                    PendingReport {
                        kind: kind.to_string(),
                        session_ref: session_ref.to_string(),
                        resume_command: resolved_cmd,
                    },
                );
            return;
        };
        let Some(current) = self.fetch(&row_id) else {
            return;
        };
        if current.agent_kind != kind {
            self.tracking
                .lock()
                .expect("tracking poisoned")
                .pending_reports
                .insert(
                    pane_id.to_string(),
                    PendingReport {
                        kind: kind.to_string(),
                        session_ref: session_ref.to_string(),
                        resume_command: resolved_cmd,
                    },
                );
            return;
        }

        let other_id: Option<String> = {
            let conn = self.conn.lock().expect("sqlite poisoned");
            conn.query_row(
                "SELECT id FROM agent_sessions WHERE agent_kind = ?1 AND session_ref = ?2 AND id != ?3 LIMIT 1",
                params![kind, session_ref, row_id],
                |row| row.get(0),
            )
            .ok()
        };

        if let Some(other_id) = other_id {
            if let Some(other) = self.fetch(&other_id) {
                self.merge_sessions(&current, &other, pane_id, session_ref, resolved_cmd);
                return;
            }
        }

        self.write_pending(&row_id);
        let cmd_json = resolved_cmd.as_deref().map(encode_vec);
        let conn = self.conn.lock().expect("sqlite poisoned");
        if conn
            .execute(
                "UPDATE agent_sessions SET session_ref = ?1, resume_command = ?2 WHERE id = ?3",
                params![session_ref, cmd_json, row_id],
            )
            .is_ok()
        {
            self.tracking.lock().expect("tracking poisoned").write_count += 1;
        }
    }

    fn merge_sessions(
        &self,
        current: &SessionRecord,
        other: &SessionRecord,
        pane_id: &str,
        session_ref: &str,
        command: Option<Vec<String>>,
    ) {
        self.write_pending(&current.id);
        self.write_pending(&other.id);
        let Some(cur) = self.fetch(&current.id) else {
            return;
        };
        let Some(oth) = self.fetch(&other.id) else {
            return;
        };
        let (older, newer) = if oth.started_at <= cur.started_at {
            (oth, cur)
        } else {
            (cur, oth)
        };
        let already_counted = {
            let tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.resumed_bindings.get(&older.id).map(String::as_str) == Some(pane_id)
        };
        let merged_cmd = command.or(older.resume_command.clone());
        let merged_json = merged_cmd.as_deref().map(encode_vec);

        let ok = {
            let mut conn = self.conn.lock().expect("sqlite poisoned");
            let committed = if let Ok(tx) = conn.transaction() {
                let r1 = tx.execute("DELETE FROM agent_sessions WHERE id = ?1", params![newer.id]);
                let r2 = tx.execute(
                    "UPDATE agent_sessions
                     SET session_ref = ?1, resume_command = ?2, pane_public_id = ?3, cwd = ?4,
                         last_state = ?5, last_active_at = ?6, ended_at = NULL, end_reason = NULL,
                         times_resumed = times_resumed + ?7
                     WHERE id = ?8",
                    params![
                        session_ref,
                        merged_json,
                        newer.pane_public_id,
                        newer.cwd,
                        state_to_db(newer.last_state),
                        newer.last_active_at,
                        if already_counted { 0i64 } else { 1i64 },
                        older.id
                    ],
                );
                r1.is_ok() && r2.is_ok() && tx.commit().is_ok()
            } else {
                false
            };
            committed
        };

        if ok {
            let mut tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.write_count += 2;
            for row in tracking.pane_rows.values_mut() {
                if *row == newer.id {
                    *row = older.id.clone();
                }
            }
            tracking
                .pane_rows
                .insert(pane_id.to_string(), older.id.clone());
            forget_tracking_state(&mut tracking, &newer.id);
        }
    }

    fn apply_pending_report(&self, pane_id: &str, kind: &str) {
        let report = {
            let mut tracking = self.tracking.lock().expect("tracking poisoned");
            if tracking
                .pending_reports
                .get(pane_id)
                .is_some_and(|r| r.kind == kind)
            {
                tracking.pending_reports.remove(pane_id)
            } else {
                None
            }
        };
        if let Some(report) = report {
            self.session_reported(pane_id, kind, &report.session_ref, report.resume_command);
        }
    }

    pub fn input_observed(&self, pane_id: &str, line: &str) {
        let Some(title) = Self::title_candidate(line) else {
            return;
        };
        let row_id = {
            let mut tracking = self.tracking.lock().expect("tracking poisoned");
            let Some(row_id) = tracking.pane_rows.get(pane_id).cloned() else {
                return;
            };
            if !tracking.awaiting_title.remove(&row_id) {
                return;
            }
            row_id
        };
        let Some(rec) = self.fetch(&row_id) else {
            return;
        };
        if rec.title.is_some() {
            return;
        }
        self.write_pending(&row_id);
        let conn = self.conn.lock().expect("sqlite poisoned");
        if conn
            .execute(
                "UPDATE agent_sessions SET title = ?1 WHERE id = ?2",
                params![title, row_id],
            )
            .is_ok()
        {
            self.tracking.lock().expect("tracking poisoned").write_count += 1;
        }
    }

    pub fn metadata_reported(&self, pane_id: &str, token: &str, value: &str) {
        if token != "title" && token != "summary" {
            return;
        }
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return;
        }
        let row_id = {
            let tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.pane_rows.get(pane_id).cloned()
        };
        let Some(row_id) = row_id else { return };
        let clean = if token == "title" {
            trimmed.chars().take(MAX_TITLE_LENGTH).collect::<String>()
        } else {
            trimmed.to_string()
        };
        self.write_pending(&row_id);
        let sql = if token == "title" {
            "UPDATE agent_sessions SET title = ?1 WHERE id = ?2"
        } else {
            "UPDATE agent_sessions SET summary = ?1 WHERE id = ?2"
        };
        let conn = self.conn.lock().expect("sqlite poisoned");
        if conn.execute(sql, params![clean, row_id]).is_ok() {
            self.tracking.lock().expect("tracking poisoned").write_count += 1;
        }
    }

    pub fn state_changed(
        &self,
        pane_id: &str,
        state: AgentState,
        branch: Option<String>,
        at: f64,
    ) {
        let should_write = {
            let mut tracking = self.tracking.lock().expect("tracking poisoned");
            let Some(row_id) = tracking.pane_rows.get(pane_id).cloned() else {
                return;
            };
            tracking.pending_states.insert(
                row_id.clone(),
                PendingState { state, at, branch },
            );
            let recent = tracking
                .last_state_write
                .get(&row_id)
                .is_some_and(|last| (at - *last) < COALESCE_INTERVAL_SECS);
            if recent {
                None
            } else {
                tracking.last_state_write.insert(row_id.clone(), at);
                Some(row_id)
            }
        };

        if let Some(row_id) = should_write {
            self.write_pending(&row_id);
        }
    }

    pub fn agent_ended(&self, pane_id: &str, reason: SessionEndReason, at: f64) {
        let row_id = {
            let mut tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.pending_reports.remove(pane_id);
            tracking.pane_rows.remove(pane_id)
        };
        let Some(row_id) = row_id else { return };
        self.write_pending(&row_id);
        let conn = self.conn.lock().expect("sqlite poisoned");
        let _ = conn.execute(
            "UPDATE agent_sessions
             SET ended_at = ?1, end_reason = ?2, last_active_at = ?3, pane_public_id = NULL
             WHERE id = ?4 AND ended_at IS NULL",
            params![at, reason.as_str(), at, row_id],
        );
        let mut tracking = self.tracking.lock().expect("tracking poisoned");
        tracking.write_count += 1;
        forget_tracking_state(&mut tracking, &row_id);
    }

    // -------------------------------------------------------------------------
    // Shell lifecycle events
    // -------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub fn shell_started(
        &self,
        pane_id: &str,
        public_id: Option<&str>,
        launch_command: &[String],
        workspace: &SessionWorkspaceInfo,
        cwd: &str,
        title: Option<&str>,
        logging_disabled: bool,
        at: f64,
    ) -> String {
        if self.shell_session_for_pane(pane_id).is_some() {
            self.shell_ended(pane_id, SessionEndReason::Exited, at, None);
        }
        let id = Uuid::new_v4().to_string();
        let clean_title = title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(MAX_TITLE_LENGTH).collect::<String>());
        let launch_json = encode_vec(launch_command);
        let ok = {
            let conn = self.conn.lock().expect("sqlite poisoned");
            conn.execute(
                "INSERT INTO agent_sessions
                 (id, agent_kind, launch_command, workspace_name, workspace_root, repo_root,
                  branch_start, branch_last, cwd, pane_public_id, title, started_at, last_active_at,
                  last_state, times_resumed, logging_disabled)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 0, ?15)",
                params![
                    id,
                    SHELL_KIND,
                    launch_json,
                    workspace.name,
                    workspace.root,
                    workspace.repo_root,
                    workspace.branch,
                    workspace.branch,
                    cwd,
                    public_id.unwrap_or(pane_id),
                    clean_title,
                    at,
                    at,
                    state_to_db(AgentState::Unknown),
                    if logging_disabled { 1i64 } else { 0i64 }
                ],
            )
            .is_ok()
        };

        if ok {
            let mut tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.write_count += 1;
            tracking.shell_rows.insert(pane_id.to_string(), id.clone());
        }
        id
    }

    pub fn shell_ended(
        &self,
        pane_id: &str,
        reason: SessionEndReason,
        at: f64,
        section_id: Option<&str>,
    ) {
        let row_id = {
            let mut tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.shell_rows.remove(pane_id)
        };
        let Some(row_id) = row_id else { return };
        self.command_log.flush();
        {
            let conn = self.conn.lock().expect("sqlite poisoned");
            let _ = conn.execute(
                "UPDATE agent_sessions
                 SET ended_at = ?1, end_reason = ?2, last_active_at = ?3
                 WHERE id = ?4 AND ended_at IS NULL",
                params![at, reason.as_str(), at, row_id],
            );
        }
        self.tracking.lock().expect("tracking poisoned").write_count += 1;
        self.saved_commands
            .move_session_entries(&row_id, section_id);
    }

    pub fn shell_cwd_changed(&self, pane_id: &str, cwd: &str, at: f64) {
        let Some(row_id) = self.shell_session_for_pane(pane_id) else {
            return;
        };
        if self.fetch(&row_id).is_some_and(|r| r.cwd == cwd) {
            return;
        }
        let conn = self.conn.lock().expect("sqlite poisoned");
        if conn
            .execute(
                "UPDATE agent_sessions SET cwd = ?1, last_active_at = ?2 WHERE id = ?3",
                params![cwd, at, row_id],
            )
            .is_ok()
        {
            self.tracking.lock().expect("tracking poisoned").write_count += 1;
        }
    }

    pub fn shell_session_for_pane(&self, pane_id: &str) -> Option<String> {
        self.tracking
            .lock()
            .expect("tracking poisoned")
            .shell_rows
            .get(pane_id)
            .cloned()
    }

    pub fn agent_session_for_pane(&self, pane_id: &str) -> Option<String> {
        self.tracking
            .lock()
            .expect("tracking poisoned")
            .pane_rows
            .get(pane_id)
            .cloned()
    }

    /// Returns the pane's active shell session id, falling back to its open agent session id.
    pub fn primary_session_for_pane(&self, pane_id: &str) -> Option<String> {
        let tracking = self.tracking.lock().expect("tracking poisoned");
        tracking
            .shell_rows
            .get(pane_id)
            .or_else(|| tracking.pane_rows.get(pane_id))
            .cloned()
    }

    pub fn latest_shell_for_pane(&self, pane_public_id: &str) -> Option<SessionRecord> {
        let conn = self.conn.lock().expect("sqlite poisoned");
        let sql = format!(
            "SELECT {COLUMNS} FROM agent_sessions
             WHERE agent_kind = ?1 AND pane_public_id = ?2
             ORDER BY started_at DESC LIMIT 1"
        );
        conn.query_row(&sql, params![SHELL_KIND, pane_public_id], row_to_record)
            .ok()
    }

    pub fn shell_resumed(
        &self,
        id: &str,
        pane_id: &str,
        public_id: Option<&str>,
        cwd: &str,
        at: f64,
    ) -> bool {
        if let Some(existing) = self.shell_session_for_pane(pane_id) {
            if existing != id {
                self.shell_ended(pane_id, SessionEndReason::Exited, at, None);
            }
        }
        let changed = {
            let conn = self.conn.lock().expect("sqlite poisoned");
            conn.execute(
                "UPDATE agent_sessions
                 SET ended_at = NULL, end_reason = NULL, times_resumed = times_resumed + 1,
                     resumed_at = ?1, last_active_at = ?2, cwd = ?3, pane_public_id = ?4
                 WHERE id = ?5 AND agent_kind = ?6",
                params![at, at, cwd, public_id.unwrap_or(pane_id), id, SHELL_KIND],
            )
            .unwrap_or(0)
        };
        if changed == 0 {
            return false;
        }
        let mut tracking = self.tracking.lock().expect("tracking poisoned");
        tracking.write_count += 1;
        tracking.shell_rows.insert(pane_id.to_string(), id.to_string());
        true
    }

    pub fn resumed(
        &self,
        id: &str,
        pane_id: &str,
        public_id: Option<&str>,
        cwd: &str,
        at: f64,
    ) -> bool {
        self.write_pending(id);
        let changed = {
            let conn = self.conn.lock().expect("sqlite poisoned");
            conn.execute(
                "UPDATE agent_sessions
                 SET ended_at = NULL, end_reason = NULL, times_resumed = times_resumed + 1,
                     resumed_at = ?1, last_active_at = ?2, cwd = ?3, pane_public_id = ?4
                 WHERE id = ?5",
                params![at, at, cwd, public_id.unwrap_or(pane_id), id],
            )
            .unwrap_or(0)
        };
        if changed == 0 {
            return false;
        }
        let mut tracking = self.tracking.lock().expect("tracking poisoned");
        tracking.write_count += 1;
        let has_fresh = tracking
            .pane_rows
            .get(pane_id)
            .is_some_and(|existing| existing != id);
        if !has_fresh {
            tracking.pane_rows.insert(pane_id.to_string(), id.to_string());
        }
        tracking
            .resumed_bindings
            .insert(id.to_string(), pane_id.to_string());
        tracking.awaiting_title.insert(id.to_string());
        true
    }

    pub fn set_logging_disabled(&self, session_id: &str, disabled: bool) {
        let conn = self.conn.lock().expect("sqlite poisoned");
        let _ = conn.execute(
            "UPDATE agent_sessions SET logging_disabled = ?1 WHERE id = ?2",
            params![if disabled { 1i64 } else { 0i64 }, session_id],
        );
    }

    pub fn app_will_terminate(&self, at: f64) {
        self.flush();
        self.command_log.flush();
        {
            let conn = self.conn.lock().expect("sqlite poisoned");
            let _ = conn.execute(
                "UPDATE agent_sessions
                 SET ended_at = ?1, end_reason = ?2, last_active_at = ?3,
                     pane_public_id = CASE WHEN agent_kind = 'shell' THEN pane_public_id ELSE NULL END
                 WHERE ended_at IS NULL",
                params![at, SessionEndReason::AppQuit.as_str(), at],
            );
        }
        let mut tracking = self.tracking.lock().expect("tracking poisoned");
        tracking.write_count += 1;
        tracking.pane_rows.clear();
        tracking.shell_rows.clear();
        tracking.awaiting_title.clear();
        tracking.resumed_bindings.clear();
        tracking.pending_reports.clear();
        tracking.last_state_write.clear();
        tracking.pending_states.clear();
    }

    pub fn flush(&self) {
        let ids: Vec<String> = {
            let tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.pending_states.keys().cloned().collect()
        };
        for id in ids {
            self.write_pending(&id);
        }
        self.command_log.flush();
    }

    // -------------------------------------------------------------------------
    // Queries & mutations
    // -------------------------------------------------------------------------

    pub fn list(&self, query: &SessionQuery) -> Vec<SessionRecord> {
        self.flush();
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let mut conditions: Vec<String> = Vec::new();
        let mut values: Vec<rusqlite::types::Value> = Vec::new();

        if let Some(kinds) = &query.kinds {
            if !kinds.is_empty() {
                let mut placeholders = Vec::with_capacity(kinds.len());
                for kind in kinds {
                    values.push(rusqlite::types::Value::Text(kind.clone()));
                    placeholders.push(format!("?{}", values.len()));
                }
                conditions.push(format!("agent_kind IN ({})", placeholders.join(", ")));
            }
        }
        if let Some(root) = query
            .workspace_root
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            values.push(rusqlite::types::Value::Text(root.to_string()));
            conditions.push(format!("LOWER(workspace_root) = LOWER(?{})", values.len()));
        }
        if let Some(since) = query.since {
            values.push(rusqlite::types::Value::Real(since));
            conditions.push(format!("last_active_at >= ?{}", values.len()));
        }
        if let Some(text) = query.text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let escaped = escape_like(text);
            let pattern = format!("%{escaped}%");
            let prefix = format!("{escaped}%");
            let mut or_parts = Vec::with_capacity(5);
            for col in ["title", "summary", "cwd", "session_ref"] {
                values.push(rusqlite::types::Value::Text(pattern.clone()));
                or_parts.push(format!("{col} LIKE ?{} ESCAPE '\\'", values.len()));
            }
            values.push(rusqlite::types::Value::Text(prefix));
            or_parts.push(format!("id LIKE ?{} ESCAPE '\\'", values.len()));
            conditions.push(format!("({})", or_parts.join(" OR ")));
        }
        if query.only_open {
            conditions.push("ended_at IS NULL".to_string());
        }
        if query.only_resumable {
            conditions.push("(agent_kind = 'shell' OR session_ref IS NOT NULL)".to_string());
        }

        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };

        values.push(rusqlite::types::Value::Integer(query.effective_limit()));
        let limit_idx = values.len();
        values.push(rusqlite::types::Value::Integer(query.effective_offset()));
        let offset_idx = values.len();

        let sql = format!(
            "SELECT {COLUMNS} FROM agent_sessions {where_clause}
             ORDER BY CASE WHEN ended_at IS NULL THEN 0 ELSE 1 END, last_active_at DESC, started_at DESC
             LIMIT ?{limit_idx} OFFSET ?{offset_idx}"
        );
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(values), row_to_record) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Returns the `limit` most recently active ended resumable sessions for the Sidebar `Recent` list.
    pub fn recent_resumable(&self, limit: usize) -> Vec<SessionRecord> {
        self.flush();
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let sql = format!(
            "SELECT {COLUMNS} FROM agent_sessions
             WHERE ended_at IS NOT NULL
               AND (agent_kind = 'shell' OR (session_ref IS NOT NULL AND resume_command IS NOT NULL))
             ORDER BY last_active_at DESC, started_at DESC
             LIMIT ?1"
        );
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![limit as i64], row_to_record) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    pub fn get(&self, id: &str) -> Option<SessionRecord> {
        self.flush();
        self.fetch(id)
    }

    pub fn rename(&self, id: &str, title: &str) -> Option<SessionRecord> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return self.get(id);
        }
        self.write_pending(id);
        let changed = {
            let conn = self.conn.lock().expect("sqlite poisoned");
            conn.execute(
                "UPDATE agent_sessions SET title = ?1 WHERE id = ?2",
                params![trimmed, id],
            )
            .unwrap_or(0)
        };
        if changed == 0 {
            return None;
        }
        let mut tracking = self.tracking.lock().expect("tracking poisoned");
        tracking.write_count += 1;
        tracking.awaiting_title.remove(id);
        drop(tracking);
        self.fetch(id)
    }

    pub fn relocate(&self, id: &str, root: &str) -> Option<SessionRecord> {
        self.write_pending(id);
        let changed = {
            let conn = self.conn.lock().expect("sqlite poisoned");
            conn.execute(
                "UPDATE agent_sessions SET cwd = ?1, workspace_root = ?2 WHERE id = ?3",
                params![root, root, id],
            )
            .unwrap_or(0)
        };
        if changed == 0 {
            return None;
        }
        self.tracking.lock().expect("tracking poisoned").write_count += 1;
        self.fetch(id)
    }

    pub fn forget(&self, id: &str) -> bool {
        let changed = {
            let conn = self.conn.lock().expect("sqlite poisoned");
            conn.execute("DELETE FROM agent_sessions WHERE id = ?1", params![id])
                .unwrap_or(0)
        };
        if changed == 0 {
            return false;
        }
        {
            let mut tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.write_count += 1;
            tracking.pane_rows.retain(|_, v| v != id);
            tracking.shell_rows.retain(|_, v| v != id);
            forget_tracking_state(&mut tracking, id);
        }
        self.command_log.delete_session(id);
        self.saved_commands.move_session_entries(id, None);
        true
    }

    pub fn prune_sessions_older_than(&self, cutoff_unix: f64) -> usize {
        let ids: Vec<String> = {
            let conn = self.conn.lock().expect("sqlite poisoned");
            let Ok(mut stmt) = conn.prepare(
                "SELECT id FROM agent_sessions WHERE ended_at IS NOT NULL AND ended_at < ?1",
            ) else {
                return 0;
            };
            let Ok(rows) = stmt.query_map(params![cutoff_unix], |row| row.get::<_, String>(0))
            else {
                return 0;
            };
            rows.filter_map(Result::ok).collect()
        };
        if ids.is_empty() {
            return 0;
        }
        {
            let conn = self.conn.lock().expect("sqlite poisoned");
            let _ = conn.execute(
                "DELETE FROM agent_sessions WHERE ended_at IS NOT NULL AND ended_at < ?1",
                params![cutoff_unix],
            );
        }
        for id in &ids {
            self.command_log.delete_session(id);
            self.saved_commands.move_session_entries(id, None);
            let mut tracking = self.tracking.lock().expect("tracking poisoned");
            forget_tracking_state(&mut tracking, id);
        }
        ids.len()
    }

    pub fn resolve_id_prefix(&self, prefix: &str) -> Result<SessionRecord, RegistryLookupError> {
        let clean = prefix.trim();
        if Uuid::parse_str(clean).is_ok() {
            return self.get(clean).ok_or(RegistryLookupError::NotFound);
        }
        if clean.len() < 4 {
            return Err(RegistryLookupError::NotFound);
        }
        let ids: Vec<String> = {
            let conn = self.conn.lock().expect("sqlite poisoned");
            let pattern = format!("{}%", escape_like(clean));
            let Ok(mut stmt) = conn.prepare(
                "SELECT id FROM agent_sessions WHERE id LIKE ?1 ESCAPE '\\' ORDER BY id",
            ) else {
                return Err(RegistryLookupError::NotFound);
            };
            let Ok(rows) = stmt.query_map(params![pattern], |row| row.get::<_, String>(0)) else {
                return Err(RegistryLookupError::NotFound);
            };
            rows.filter_map(Result::ok).collect()
        };
        match ids.len() {
            0 => Err(RegistryLookupError::NotFound),
            1 => self.get(&ids[0]).ok_or(RegistryLookupError::NotFound),
            _ => Err(RegistryLookupError::Ambiguous(ids)),
        }
    }

    /// Cleans a typed user line into a session title candidate, or `None` if trivial.
    pub fn title_candidate(line: &str) -> Option<String> {
        let stripped = AnsiStripper::strip_all(line.as_bytes());
        let text = String::from_utf8_lossy(&stripped);
        let filtered: String = text.chars().filter(|c| !c.is_control()).collect();
        let trimmed = filtered.trim();
        if trimmed.chars().count() < 3 {
            return None;
        }
        if trimmed.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower == "y" || lower == "n" {
            return None;
        }
        Some(trimmed.chars().take(MAX_TITLE_LENGTH).collect())
    }

    // -------------------------------------------------------------------------
    // Internal helpers
    // -------------------------------------------------------------------------

    fn write_pending(&self, row_id: &str) {
        let pending = {
            let mut tracking = self.tracking.lock().expect("tracking poisoned");
            tracking.pending_states.remove(row_id)
        };
        let Some(pending) = pending else { return };
        let conn = self.conn.lock().expect("sqlite poisoned");
        if conn
            .execute(
                "UPDATE agent_sessions
                 SET last_state = ?1, last_active_at = ?2, branch_last = COALESCE(?3, branch_last)
                 WHERE id = ?4",
                params![state_to_db(pending.state), pending.at, pending.branch, row_id],
            )
            .is_ok()
        {
            self.tracking.lock().expect("tracking poisoned").write_count += 1;
        }
    }

    fn fetch(&self, id: &str) -> Option<SessionRecord> {
        let conn = self.conn.lock().expect("sqlite poisoned");
        let sql = format!("SELECT {COLUMNS} FROM agent_sessions WHERE id = ?1");
        conn.query_row(&sql, params![id], row_to_record).ok()
    }
}

fn forget_tracking_state(tracking: &mut TrackingState, row_id: &str) {
    tracking.awaiting_title.remove(row_id);
    tracking.pending_states.remove(row_id);
    tracking.last_state_write.remove(row_id);
    tracking.resumed_bindings.remove(row_id);
}

fn encode_vec(items: &[String]) -> String {
    serde_json::to_string(items).unwrap_or_else(|_| "[]".to_string())
}

fn decode_vec(raw: Option<String>) -> Option<Vec<String>> {
    raw.and_then(|s| serde_json::from_str(&s).ok())
}

fn state_to_db(state: AgentState) -> &'static str {
    match state {
        AgentState::Working => "working",
        AgentState::Blocked => "blocked",
        AgentState::Done => "done",
        AgentState::Idle => "idle",
        AgentState::Unknown => "unknown",
    }
}

fn state_from_db(raw: &str) -> AgentState {
    match raw {
        "working" => AgentState::Working,
        "blocked" => AgentState::Blocked,
        "done" => AgentState::Done,
        "idle" => AgentState::Idle,
        _ => AgentState::Unknown,
    }
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRecord> {
    let resume_raw: Option<String> = row.get(3)?;
    let launch_raw: Option<String> = row.get(4)?;
    let last_state_raw: String = row.get(17)?;
    let end_reason_raw: Option<String> = row.get(18)?;
    Ok(SessionRecord {
        id: row.get(0)?,
        agent_kind: row.get(1)?,
        session_ref: row.get(2)?,
        resume_command: decode_vec(resume_raw),
        launch_command: decode_vec(launch_raw).unwrap_or_default(),
        workspace_name: row.get(5)?,
        workspace_root: row.get(6)?,
        repo_root: row.get(7)?,
        branch_start: row.get(8)?,
        branch_last: row.get(9)?,
        cwd: row.get(10)?,
        pane_public_id: row.get(11)?,
        title: row.get(12)?,
        summary: row.get(13)?,
        started_at: row.get(14)?,
        last_active_at: row.get(15)?,
        ended_at: row.get(16)?,
        last_state: state_from_db(&last_state_raw),
        end_reason: end_reason_raw.as_deref().and_then(SessionEndReason::from_db),
        times_resumed: row.get(19)?,
        resumed_at: row.get(20)?,
        logging_disabled: row.get::<_, i64>(21)? != 0,
    })
}

pub fn unix_now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
