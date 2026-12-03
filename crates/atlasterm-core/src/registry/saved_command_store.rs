//! Saved commands store backed by `saved_commands` in `sessions.db` (spec 29 §A).

use rusqlite::{params, Connection};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

use crate::agents::AgentManifest;
use crate::command_log::SelectionToCommand;
use crate::registry::types::{SavedCommand, SavedCommandScope};

const COLUMNS: &str =
    "id, scope, owner, name, text, sort, created_at, updated_at, source_command_id";

/// Thread-safe CRUD + ordering store for saved commands.
#[derive(Clone)]
pub struct SavedCommandStore {
    conn: Arc<Mutex<Connection>>,
}

impl SavedCommandStore {
    pub fn new(conn: Arc<Mutex<Connection>>) -> Self {
        Self { conn }
    }

    /// Lists entries visible to a pane: its session's, then its section's, then `all`
    /// (global + entries seeded for `agent_kind`), ordered by `sort`.
    pub fn list(
        &self,
        session_id: Option<&str>,
        section_id: Option<&str>,
        agent_kind: Option<&str>,
    ) -> Vec<SavedCommand> {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let sql = format!(
            "SELECT {COLUMNS} FROM saved_commands
             WHERE (scope = 'session' AND owner = ?1)
                OR (scope = 'section' AND owner = ?2)
                OR (scope = 'all' AND (owner IS NULL OR owner = ?3))
             ORDER BY CASE scope WHEN 'session' THEN 0 WHEN 'section' THEN 1 ELSE 2 END,
                      sort, created_at, rowid"
        );
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![session_id, section_id, agent_kind], row_to_saved)
        else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    pub fn get(&self, id: &str) -> Option<SavedCommand> {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let sql = format!("SELECT {COLUMNS} FROM saved_commands WHERE id = ?1");
        conn.query_row(&sql, params![id], row_to_saved).ok()
    }

    pub fn is_saved(&self, source_command_id: i64) -> bool {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        conn.query_row(
            "SELECT 1 FROM saved_commands WHERE source_command_id = ?1 LIMIT 1",
            params![source_command_id],
            |_| Ok(true),
        )
        .unwrap_or(false)
    }

    /// Returns all `source_command_id` values saved from `session_id` (even if moved to section/all).
    pub fn saved_ids_for_session(&self, session_id: &str) -> HashSet<i64> {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let sql = "SELECT source_command_id FROM saved_commands
                   WHERE source_command_id IS NOT NULL AND scope = 'session' AND owner = ?1
                   UNION
                   SELECT s.source_command_id FROM saved_commands s
                   JOIN shell_commands c ON c.id = s.source_command_id
                   WHERE c.session_id = ?1 AND s.source_command_id IS NOT NULL";
        let Ok(mut stmt) = conn.prepare(sql) else {
            return HashSet::new();
        };
        let Ok(rows) = stmt.query_map(params![session_id], |row| row.get::<_, i64>(0)) else {
            return HashSet::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    pub fn delete_by_source_command_id(&self, source_command_id: i64) -> usize {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        conn.execute(
            "DELETE FROM saved_commands WHERE source_command_id = ?1",
            params![source_command_id],
        )
        .unwrap_or(0)
    }

    pub fn count_section(&self, section_id: &str) -> usize {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        conn.query_row(
            "SELECT COUNT(*) FROM saved_commands WHERE scope = 'section' AND owner = ?1",
            params![section_id],
            |row| row.get::<_, i64>(0),
        )
        .map(|n| n.max(0) as usize)
        .unwrap_or(0)
    }

    /// Inserts or updates a saved command, deduplicating names case-insensitively within `(scope, owner)`.
    pub fn save(&self, mut cmd: SavedCommand) -> SavedCommand {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        save_locked(&conn, &mut cmd, unix_now());
        cmd
    }

    pub fn rename(&self, id: &str, name: &str) -> Option<SavedCommand> {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let sql = format!("SELECT {COLUMNS} FROM saved_commands WHERE id = ?1");
        let mut cmd = conn.query_row(&sql, params![id], row_to_saved).ok()?;
        cmd.name = name.to_string();
        save_locked(&conn, &mut cmd, unix_now());
        Some(cmd)
    }

    pub fn move_scope(
        &self,
        id: &str,
        scope: SavedCommandScope,
        owner: Option<String>,
    ) -> Option<SavedCommand> {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let sql = format!("SELECT {COLUMNS} FROM saved_commands WHERE id = ?1");
        let mut cmd = conn.query_row(&sql, params![id], row_to_saved).ok()?;
        cmd.scope = scope;
        cmd.owner = owner;
        save_locked(&conn, &mut cmd, unix_now());
        Some(cmd)
    }

    pub fn reorder(&self, ids: &[String]) {
        let mut conn = self.conn.lock().expect("sqlite connection poisoned");
        let stamp = unix_now();
        let Ok(tx) = conn.transaction() else {
            return;
        };
        for (idx, id) in ids.iter().enumerate() {
            let _ = tx.execute(
                "UPDATE saved_commands SET sort = ?1, updated_at = ?2 WHERE id = ?3",
                params![idx as i64, stamp, id],
            );
        }
        let _ = tx.commit();
    }

    pub fn delete(&self, id: &str) -> bool {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        conn.execute("DELETE FROM saved_commands WHERE id = ?1", params![id])
            .unwrap_or(0)
            > 0
    }

    pub fn move_session_entries(&self, session_id: &str, to_section: Option<&str>) -> usize {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let sql = format!(
            "SELECT {COLUMNS} FROM saved_commands
             WHERE scope = 'session' AND owner = ?1
             ORDER BY sort, created_at, rowid"
        );
        let entries: Vec<SavedCommand> = {
            let Ok(mut stmt) = conn.prepare(&sql) else {
                return 0;
            };
            let Ok(rows) = stmt.query_map(params![session_id], row_to_saved) else {
                return 0;
            };
            rows.filter_map(Result::ok).collect()
        };

        let target_scope = if to_section.is_some() {
            SavedCommandScope::Section
        } else {
            SavedCommandScope::All
        };
        let target_owner = to_section.map(str::to_string);
        let stamp = unix_now();
        let count = entries.len();
        for mut entry in entries {
            entry.scope = target_scope;
            entry.owner = target_owner.clone();
            save_locked(&conn, &mut entry, stamp);
        }
        count
    }

    pub fn move_section_entries_to_all(&self, section_id: &str) -> usize {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let sql = format!(
            "SELECT {COLUMNS} FROM saved_commands
             WHERE scope = 'section' AND owner = ?1
             ORDER BY sort, rowid"
        );
        let entries: Vec<SavedCommand> = {
            let Ok(mut stmt) = conn.prepare(&sql) else {
                return 0;
            };
            let Ok(rows) = stmt.query_map(params![section_id], row_to_saved) else {
                return 0;
            };
            rows.filter_map(Result::ok).collect()
        };
        let stamp = unix_now();
        let count = entries.len();
        for mut entry in entries {
            entry.scope = SavedCommandScope::All;
            entry.owner = None;
            save_locked(&conn, &mut entry, stamp);
        }
        count
    }

    pub fn delete_section_entries(&self, section_id: &str) -> usize {
        let conn = self.conn.lock().expect("sqlite connection poisoned");
        conn.execute(
            "DELETE FROM saved_commands WHERE scope = 'section' AND owner = ?1",
            params![section_id],
        )
        .unwrap_or(0)
    }

    /// Seeds manifest-defined saved commands (plus Claude defaults if manifest omits them) once per kind.
    pub fn seed_if_needed(
        &self,
        agent_kind: &str,
        manifests: &[AgentManifest],
        seeded_kinds: &mut HashSet<String>,
    ) -> Vec<SavedCommand> {
        if agent_kind.is_empty() || seeded_kinds.contains(agent_kind) {
            return Vec::new();
        }
        let mut defaults: Vec<(String, String)> = manifests
            .iter()
            .find(|m| m.id == agent_kind)
            .map(|m| {
                m.saved_commands
                    .iter()
                    .map(|c| (c.name.clone(), c.text.clone()))
                    .collect()
            })
            .unwrap_or_default();

        // Spec 29 §B built-in defaults for Claude Code when not already declared in manifest JSON.
        if defaults.is_empty() && agent_kind == "claude" {
            defaults.push(("Approve".to_string(), "y".to_string()));
            defaults.push(("Compact".to_string(), "/compact".to_string()));
        }

        let conn = self.conn.lock().expect("sqlite connection poisoned");
        let stamp = unix_now();
        let mut created = Vec::with_capacity(defaults.len());
        for (name, text) in defaults {
            let mut cmd = SavedCommand {
                id: Uuid::new_v4().to_string(),
                scope: SavedCommandScope::All,
                owner: Some(agent_kind.to_string()),
                name,
                text,
                sort: 0,
                created_at: stamp,
                updated_at: stamp,
                source_command_id: None,
            };
            save_locked(&conn, &mut cmd, stamp);
            created.push(cmd);
        }
        seeded_kinds.insert(agent_kind.to_string());
        created
    }
}

fn save_locked(conn: &Connection, cmd: &mut SavedCommand, stamp: f64) {
    if cmd.id.trim().is_empty() {
        cmd.id = Uuid::new_v4().to_string();
    }
    if cmd.scope == SavedCommandScope::All
        && cmd.owner.as_deref().is_some_and(|o| o.trim().is_empty())
    {
        cmd.owner = None;
    }

    let existing: Option<SavedCommand> = {
        let sql = format!("SELECT {COLUMNS} FROM saved_commands WHERE id = ?1");
        conn.query_row(&sql, params![cmd.id], row_to_saved).ok()
    };

    let trimmed = cmd.name.trim();
    let base = if trimmed.is_empty() {
        let fallback = SelectionToCommand::default_name(&cmd.text);
        if fallback.is_empty() {
            "Command".to_string()
        } else {
            fallback
        }
    } else {
        trimmed.to_string()
    };
    cmd.name = unique_name(conn, &base, cmd.scope, cmd.owner.as_deref(), &cmd.id);
    cmd.updated_at = stamp;

    if let Some(prev) = existing {
        cmd.created_at = prev.created_at;
        if prev.scope == cmd.scope && prev.owner == cmd.owner {
            cmd.sort = prev.sort;
        } else {
            cmd.sort = next_sort(conn, cmd.scope, cmd.owner.as_deref());
        }
        let _ = conn.execute(
            "UPDATE saved_commands
             SET scope = ?1, owner = ?2, name = ?3, text = ?4, sort = ?5, updated_at = ?6, source_command_id = ?7
             WHERE id = ?8",
            params![
                cmd.scope.as_str(),
                cmd.owner,
                cmd.name,
                cmd.text,
                cmd.sort,
                cmd.updated_at,
                cmd.source_command_id,
                cmd.id
            ],
        );
    } else {
        cmd.created_at = stamp;
        cmd.sort = next_sort(conn, cmd.scope, cmd.owner.as_deref());
        let _ = conn.execute(
            "INSERT INTO saved_commands
             (id, scope, owner, name, text, sort, created_at, updated_at, source_command_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                cmd.id,
                cmd.scope.as_str(),
                cmd.owner,
                cmd.name,
                cmd.text,
                cmd.sort,
                cmd.created_at,
                cmd.updated_at,
                cmd.source_command_id
            ],
        );
    }
}

fn unique_name(
    conn: &Connection,
    base: &str,
    scope: SavedCommandScope,
    owner: Option<&str>,
    excluding_id: &str,
) -> String {
    let mut taken = HashSet::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT name FROM saved_commands WHERE scope = ?1 AND owner IS ?2 AND id != ?3",
    ) {
        if let Ok(rows) = stmt.query_map(params![scope.as_str(), owner, excluding_id], |row| {
            row.get::<_, String>(0)
        }) {
            for name in rows.filter_map(Result::ok) {
                taken.insert(name.to_lowercase());
            }
        }
    }
    if !taken.contains(&base.to_lowercase()) {
        return base.to_string();
    }
    let mut n = 2usize;
    while taken.contains(&format!("{base} {n}").to_lowercase()) {
        n += 1;
    }
    format!("{base} {n}")
}

fn next_sort(conn: &Connection, scope: SavedCommandScope, owner: Option<&str>) -> i64 {
    conn.query_row(
        "SELECT MAX(sort) FROM saved_commands WHERE scope = ?1 AND owner IS ?2",
        params![scope.as_str(), owner],
        |row| row.get::<_, Option<i64>>(0),
    )
    .ok()
    .flatten()
    .map_or(0, |max| max + 1)
}

fn row_to_saved(row: &rusqlite::Row<'_>) -> rusqlite::Result<SavedCommand> {
    let scope_raw: String = row.get(1)?;
    let scope = SavedCommandScope::from_db(&scope_raw).unwrap_or(SavedCommandScope::All);
    Ok(SavedCommand {
        id: row.get(0)?,
        scope,
        owner: row.get(2)?,
        name: row.get(3)?,
        text: row.get(4)?,
        sort: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
        source_command_id: row.get(8)?,
    })
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
