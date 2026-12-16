//! Buffered SQLite store for `shell_commands` (spec 27 §C).

use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::command_log::{CommandLogEvent, SecretRedactor};
use crate::registry::types::{
    escape_like, CommandLogLimits, RankedCommand, ShellCommandRecord, ShellCommandWithSession,
};

enum PendingOp {
    Start {
        session_id: String,
        seq: i64,
        at: f64,
        cwd: String,
        command: String,
    },
    End {
        session_id: String,
        seq: i64,
        at: f64,
        exit_code: Option<i32>,
        output: Option<String>,
        bytes: i64,
        truncated: bool,
    },
}

#[derive(Default)]
struct BufferState {
    pending: Vec<PendingOp>,
    last_seq: HashMap<String, i64>,
    open_seq: HashMap<String, i64>,
}

/// Thread-safe command log backed by `sessions.db`.
#[derive(Clone)]
pub struct CommandLogStore {
    conn: Arc<Mutex<Connection>>,
    limits: CommandLogLimits,
    redacts: bool,
    buf: Arc<Mutex<BufferState>>,
}

impl CommandLogStore {
    pub fn new(
        conn: Arc<Mutex<Connection>>,
        limits: CommandLogLimits,
        redacts: bool,
    ) -> Self {
        Self {
            conn,
            limits,
            redacts,
            buf: Arc::new(Mutex::new(BufferState::default())),
        }
    }

    pub fn limits(&self) -> CommandLogLimits {
        self.limits
    }

    /// Buffers a parser event for `session_id`. `PromptShown` and `CwdChanged` are ignored.
    pub fn append(&self, event: &CommandLogEvent, session_id: &str, log_output: bool) {
        let mut state = self.buf.lock().expect("command log buffer poisoned");
        match event {
            CommandLogEvent::PromptShown | CommandLogEvent::CwdChanged { .. } => {}
            CommandLogEvent::CommandStarted { cmd, cwd, at } => {
                if let Some(open) = state.open_seq.get(session_id).copied() {
                    state.pending.push(PendingOp::End {
                        session_id: session_id.to_string(),
                        seq: open,
                        at: *at,
                        exit_code: None,
                        output: None,
                        bytes: 0,
                        truncated: false,
                    });
                }
                let seq = self.next_seq(&mut state, session_id);
                state.open_seq.insert(session_id.to_string(), seq);
                state.pending.push(PendingOp::Start {
                    session_id: session_id.to_string(),
                    seq,
                    at: *at,
                    cwd: self.redact(cwd.as_deref().unwrap_or("")),
                    command: self.redact(cmd.as_deref().unwrap_or("")),
                });
            }
            CommandLogEvent::CommandEnded {
                exit_code,
                at,
                output,
            } => {
                let Some(seq) = state.open_seq.remove(session_id) else {
                    return;
                };
                state.pending.push(PendingOp::End {
                    session_id: session_id.to_string(),
                    seq,
                    at: *at,
                    exit_code: *exit_code,
                    output: log_output.then(|| self.redact(&output.text)),
                    bytes: output.total_bytes as i64,
                    truncated: output.truncated,
                });
            }
        }
    }

    /// Writes all buffered ops in one SQLite transaction.
    pub fn flush(&self) {
        let ops = {
            let mut state = self.buf.lock().expect("command log buffer poisoned");
            if state.pending.is_empty() {
                return;
            }
            std::mem::take(&mut state.pending)
        };

        let mut conn = self.conn.lock().expect("sqlite connection poisoned");
        let Ok(tx) = conn.transaction() else {
            return;
        };

        for op in ops {
            match op {
                PendingOp::Start {
                    session_id,
                    seq,
                    at,
                    cwd,
                    command,
                } => {
                    let _ = tx.execute(
                        "INSERT INTO shell_commands (session_id, seq, started_at, cwd, command, output_bytes, truncated)
                         SELECT ?1, ?2, ?3, ?4, ?5, 0, 0
                         WHERE NOT EXISTS (SELECT 1 FROM agent_sessions WHERE id = ?1 AND logging_disabled != 0)",
                        params![session_id, seq, at, cwd, command],
                    );
                }
                PendingOp::End {
                    session_id,
                    seq,
                    at,
                    exit_code,
                    output,
                    bytes,
                    truncated,
                } => {
                    let _ = tx.execute(
                        "UPDATE shell_commands
                         SET ended_at = ?1, exit_code = ?2, output = ?3, output_bytes = ?4, truncated = ?5
                         WHERE session_id = ?6 AND seq = ?7 AND ended_at IS NULL",
                        params![
                            at,
                            exit_code,
                            output,
                            bytes,
                            if truncated { 1i64 } else { 0i64 },
                            session_id,
                            seq
                        ],
                    );
                }
            }
        }
        let _ = tx.commit();
    }

    /// Deletes every command row (and buffered ops) belonging to `session_id`.
    pub fn delete_session(&self, session_id: &str) {
        {
            let mut state = self.buf.lock().expect("command log buffer poisoned");
            state.pending.retain(|op| match op {
                PendingOp::Start { session_id: s, .. } | PendingOp::End { session_id: s, .. } => {
                    s != session_id
                }
            });
            state.open_seq.remove(session_id);
            state.last_seq.remove(session_id);
        }
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let _ = conn.execute(
            "DELETE FROM shell_commands WHERE session_id = ?1",
            params![session_id],
        );
    }

    /// Enforces `max_commands` and `max_output_bytes`, pruning oldest ended sessions first.
    pub fn prune(&self) -> usize {
        self.flush();
        let mut conn = self.conn.lock().expect("sqlite connection poisoned");
        let rows: Vec<(i64, usize)> = {
            let Ok(mut stmt) = conn.prepare(
                "SELECT c.id, COALESCE(LENGTH(CAST(c.output AS BLOB)), 0)
                 FROM shell_commands c
                 LEFT JOIN agent_sessions s ON s.id = c.session_id
                 ORDER BY CASE WHEN s.id IS NULL OR s.ended_at IS NOT NULL THEN 0 ELSE 1 END,
                          COALESCE(s.ended_at, s.started_at, c.started_at),
                          c.session_id,
                          c.seq",
            ) else {
                return 0;
            };
            let Ok(mapped) = stmt.query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?.max(0) as usize))
            }) else {
                return 0;
            };
            mapped.filter_map(Result::ok).collect()
        };

        let mut count = rows.len();
        let mut total_bytes: usize = rows.iter().map(|(_, b)| *b).sum();
        let mut doomed = Vec::new();
        for (id, bytes) in rows {
            if count <= self.limits.max_commands && total_bytes <= self.limits.max_output_bytes {
                break;
            }
            doomed.push(id);
            count = count.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(bytes);
        }

        if doomed.is_empty() {
            return 0;
        }

        let Ok(tx) = conn.transaction() else {
            return 0;
        };
        for chunk in doomed.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = format!("DELETE FROM shell_commands WHERE id IN ({placeholders})");
            let params_vec: Vec<rusqlite::types::Value> =
                chunk.iter().map(|id| rusqlite::types::Value::Integer(*id)).collect();
            let _ = tx.execute(&sql, rusqlite::params_from_iter(params_vec));
        }
        let _ = tx.commit();
        doomed.len()
    }

    /// Returns a session's commands newest-first, optionally filtered by `before_seq` or substring.
    pub fn commands(
        &self,
        session_id: &str,
        limit: usize,
        before_seq: Option<i64>,
        matching: Option<&str>,
    ) -> Vec<ShellCommandRecord> {
        self.flush();
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let mut sql = format!(
            "SELECT {COLUMNS} FROM shell_commands WHERE session_id = ?1 AND command != ''"
        );
        let mut values: Vec<rusqlite::types::Value> =
            vec![rusqlite::types::Value::Text(session_id.to_string())];

        if let Some(before) = before_seq {
            let idx = values.len() + 1;
            sql.push_str(&format!(" AND seq < ?{idx}"));
            values.push(rusqlite::types::Value::Integer(before));
        }
        if let Some(text) = matching.map(str::trim).filter(|s| !s.is_empty()) {
            let pattern = format!("%{}%", escape_like(text));
            let idx1 = values.len() + 1;
            let idx2 = values.len() + 2;
            sql.push_str(&format!(
                " AND (command LIKE ?{idx1} ESCAPE '\\' OR output LIKE ?{idx2} ESCAPE '\\')"
            ));
            values.push(rusqlite::types::Value::Text(pattern.clone()));
            values.push(rusqlite::types::Value::Text(pattern));
        }
        let limit_idx = values.len() + 1;
        sql.push_str(&format!(" ORDER BY seq DESC LIMIT ?{limit_idx}"));
        values.push(rusqlite::types::Value::Integer(limit as i64));

        let Ok(mut stmt) = conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(values), row_to_command) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Returns the `limit` most recent distinct non-empty commands run in `session_id`, newest first.
    pub fn recent_unique_commands(&self, session_id: &str, limit: usize) -> Vec<ShellCommandRecord> {
        self.flush();
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let sql = format!(
            "SELECT {COLUMNS} FROM shell_commands
             WHERE id IN (
                 SELECT id FROM (
                     SELECT id, ROW_NUMBER() OVER (PARTITION BY command ORDER BY seq DESC, id DESC) AS rn
                     FROM shell_commands
                     WHERE session_id = ?1 AND command != ''
                 )
                 WHERE rn = 1
             )
             ORDER BY seq DESC, id DESC
             LIMIT ?2"
        );
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![session_id, limit as i64], row_to_command) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Groups commands from all sessions by trimmed text and ranks them (macOS `rankedUniqueCommands`).
    ///
    /// Order: `MIN(count, 10)` descending, then the newest run's `started_at`/`id` descending.
    /// `matching` keeps groups where any run's command or output contains the text; `count` and
    /// `last_run` still describe the whole group.
    pub fn ranked_unique_commands(
        &self,
        limit: usize,
        matching: Option<&str>,
    ) -> Vec<RankedCommand> {
        self.flush();
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let mut values: Vec<rusqlite::types::Value> = Vec::new();
        let mut filter = String::new();
        if let Some(text) = matching.map(str::trim).filter(|s| !s.is_empty()) {
            filter = " AND g.key IN (SELECT TRIM(command) FROM shell_commands
                                     WHERE TRIM(command) LIKE ?1 ESCAPE '\\' OR output LIKE ?1 ESCAPE '\\')"
                .to_string();
            values.push(rusqlite::types::Value::Text(format!("%{}%", escape_like(text))));
        }
        let limit_idx = values.len() + 1;
        values.push(rusqlite::types::Value::Integer(limit as i64));
        let sql = format!(
            "WITH g AS (
                 SELECT id, TRIM(command) AS key,
                        ROW_NUMBER() OVER (PARTITION BY TRIM(command) ORDER BY started_at DESC, id DESC) AS rn,
                        COUNT(*) OVER (PARTITION BY TRIM(command)) AS cnt
                 FROM shell_commands
                 WHERE TRIM(command) != ''
             )
             SELECT c.id, c.session_id, c.seq, c.started_at, c.ended_at, c.cwd, c.command,
                    c.exit_code, c.output, c.output_bytes, c.truncated, g.key, g.cnt
             FROM g JOIN shell_commands c ON c.id = g.id
             WHERE g.rn = 1{filter}
             ORDER BY MIN(g.cnt, 10) DESC, c.started_at DESC, c.id DESC
             LIMIT ?{limit_idx}"
        );
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(values), |row| {
            Ok(RankedCommand {
                last_run: row_to_command(row)?,
                command: row.get(11)?,
                count: row.get::<_, i64>(12)?.max(0) as usize,
            })
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    /// Searches across all sessions' commands (command line or captured output), newest first.
    pub fn search(&self, text: &str, limit: usize) -> Vec<ShellCommandWithSession> {
        self.search_filtered(text, None, limit)
    }

    /// Like [`search`](Self::search), optionally restricted to one `session_id`.
    pub fn search_filtered(
        &self,
        text: &str,
        session_id: Option<&str>,
        limit: usize,
    ) -> Vec<ShellCommandWithSession> {
        self.flush();
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let trimmed = text.trim();
        let mut values: Vec<rusqlite::types::Value> = Vec::new();
        let mut sql = "SELECT c.id, c.session_id, c.seq, c.started_at, c.ended_at, c.cwd, c.command,
                        c.exit_code, c.output, c.output_bytes, c.truncated,
                        s.title, s.agent_kind, s.workspace_name
                 FROM shell_commands c
                 LEFT JOIN agent_sessions s ON s.id = c.session_id
                 WHERE c.command != ''"
            .to_string();
        if !trimmed.is_empty() {
            let pattern = format!("%{}%", escape_like(trimmed));
            values.push(rusqlite::types::Value::Text(pattern));
            sql.push_str(" AND (c.command LIKE ?1 ESCAPE '\\' OR c.output LIKE ?1 ESCAPE '\\')");
        }
        if let Some(id) = session_id {
            values.push(rusqlite::types::Value::Text(id.to_string()));
            sql.push_str(&format!(" AND c.session_id = ?{}", values.len()));
        }
        values.push(rusqlite::types::Value::Integer(limit as i64));
        sql.push_str(&format!(
            " ORDER BY c.started_at DESC, c.id DESC LIMIT ?{}",
            values.len()
        ));

        let Ok(mut stmt) = conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(values), |row| {
            let record = row_to_command(row)?;
            Ok(ShellCommandWithSession {
                record,
                session_title: row.get(11)?,
                agent_kind: row.get(12)?,
                workspace_name: row.get(13)?,
            })
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    pub fn count(&self) -> usize {
        self.flush();
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        conn.query_row("SELECT COUNT(*) FROM shell_commands", [], |row| {
            row.get::<_, i64>(0)
        })
        .map(|n| n.max(0) as usize)
        .unwrap_or(0)
    }

    fn redact(&self, text: &str) -> String {
        if self.redacts {
            SecretRedactor::redact(text)
        } else {
            text.to_string()
        }
    }

    fn next_seq(&self, state: &mut BufferState, session_id: &str) -> i64 {
        let last = if let Some(known) = state.last_seq.get(session_id).copied() {
            known
        } else {
            let conn = self.conn.lock().expect("sqlite connection poisoned");
            conn.query_row(
                "SELECT COALESCE(MAX(seq), 0) FROM shell_commands WHERE session_id = ?1",
                params![session_id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0)
        };
        let next = last + 1;
        state.last_seq.insert(session_id.to_string(), next);
        next
    }
}

const COLUMNS: &str =
    "id, session_id, seq, started_at, ended_at, cwd, command, exit_code, output, output_bytes, truncated";

fn row_to_command(row: &rusqlite::Row<'_>) -> rusqlite::Result<ShellCommandRecord> {
    Ok(ShellCommandRecord {
        id: row.get(0)?,
        session_id: row.get(1)?,
        seq: row.get(2)?,
        started_at: row.get(3)?,
        ended_at: row.get(4)?,
        cwd: row.get(5)?,
        command: row.get(6)?,
        exit_code: row.get(7)?,
        output: row.get(8)?,
        output_bytes: row.get(9)?,
        truncated: row.get::<_, i64>(10)? != 0,
    })
}
