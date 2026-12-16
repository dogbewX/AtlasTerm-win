//! SQLite schema migrations v1..v5 for `sessions.db` (specs 16, 27, 29, 30).

use rusqlite::{params, Connection, Result};
use std::collections::HashSet;

pub const LATEST_VERSION: i32 = 5;

const MIGRATION_V1: &str = r#"
CREATE TABLE agent_sessions (
    id TEXT PRIMARY KEY NOT NULL,
    agent_kind TEXT NOT NULL,
    session_ref TEXT,
    resume_command TEXT,
    launch_command TEXT NOT NULL,
    workspace_name TEXT NOT NULL,
    workspace_root TEXT NOT NULL,
    repo_root TEXT,
    branch_start TEXT,
    branch_last TEXT,
    cwd TEXT NOT NULL,
    pane_public_id TEXT,
    title TEXT,
    summary TEXT,
    started_at REAL NOT NULL,
    last_active_at REAL NOT NULL,
    ended_at REAL,
    last_state TEXT NOT NULL,
    end_reason TEXT,
    times_resumed INTEGER NOT NULL DEFAULT 0,
    resumed_at REAL
);
CREATE INDEX agent_sessions_kind_started ON agent_sessions (agent_kind, started_at DESC);
CREATE INDEX agent_sessions_workspace_started ON agent_sessions (workspace_root, started_at DESC);
CREATE UNIQUE INDEX agent_sessions_kind_ref ON agent_sessions (agent_kind, session_ref)
    WHERE session_ref IS NOT NULL;
"#;

const MIGRATION_V2: &str = r#"
CREATE TABLE shell_commands (
    id INTEGER PRIMARY KEY,
    session_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    started_at REAL NOT NULL,
    ended_at REAL,
    cwd TEXT NOT NULL DEFAULT '',
    command TEXT NOT NULL DEFAULT '',
    exit_code INTEGER,
    output TEXT,
    output_bytes INTEGER NOT NULL DEFAULT 0,
    truncated INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX shell_commands_session_seq ON shell_commands (session_id, seq);
ALTER TABLE agent_sessions ADD COLUMN logging_disabled INTEGER NOT NULL DEFAULT 0;
"#;

const MIGRATION_V3: &str = r#"
CREATE TABLE saved_commands (
    id TEXT PRIMARY KEY NOT NULL,
    scope TEXT NOT NULL,
    owner TEXT,
    name TEXT NOT NULL,
    text TEXT NOT NULL,
    sort INTEGER NOT NULL DEFAULT 0,
    created_at REAL NOT NULL,
    updated_at REAL NOT NULL,
    source_command_id INTEGER
);
CREATE INDEX saved_commands_scope_owner_sort ON saved_commands (scope, owner, sort);
"#;

const MIGRATION_V5: &str = "CREATE INDEX shell_commands_trimmed_command_started ON shell_commands (TRIM(command), started_at DESC);";

/// Configures WAL mode / busy timeout and applies any migrations above `PRAGMA user_version`.
pub fn run_migrations(conn: &mut Connection, enable_wal: bool) -> Result<()> {
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    if enable_wal {
        let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    }

    let current: i32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if current >= LATEST_VERSION {
        return Ok(());
    }

    for version in (current + 1)..=LATEST_VERSION {
        let tx = conn.transaction()?;
        match version {
            1 => tx.execute_batch(MIGRATION_V1)?,
            2 => tx.execute_batch(MIGRATION_V2)?,
            3 => tx.execute_batch(MIGRATION_V3)?,
            4 => migrate_saved_commands_to_all(&tx)?,
            5 => tx.execute_batch(MIGRATION_V5)?,
            _ => {}
        }
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }

    Ok(())
}

/// Re-homes all pre-v4 `session`-scope saved commands to owner-less `all` with case-insensitive
/// name de-duplication (` 2`, ` 3`, ...).
fn migrate_saved_commands_to_all(conn: &Connection) -> Result<()> {
    let mut taken: HashSet<String> = HashSet::new();
    let mut max_sort: i64 = -1;

    {
        let mut stmt = conn.prepare(
            "SELECT name, sort FROM saved_commands WHERE scope = 'all' AND owner IS NULL",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (name, sort) = row?;
            taken.insert(name.to_lowercase());
            if sort > max_sort {
                max_sort = sort;
            }
        }
    }

    let session_rows: Vec<(String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT id, name FROM saved_commands WHERE scope = 'session' ORDER BY sort, created_at, rowid",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<Result<Vec<_>>>()?
    };

    for (next_sort, (id, base)) in (max_sort + 1..).zip(session_rows) {
        let mut unique = base.clone();
        if taken.contains(&unique.to_lowercase()) {
            let mut n = 2usize;
            while taken.contains(&format!("{base} {n}").to_lowercase()) {
                n += 1;
            }
            unique = format!("{base} {n}");
        }
        taken.insert(unique.to_lowercase());
        conn.execute(
            "UPDATE saved_commands SET scope = 'all', owner = NULL, name = ?1, sort = ?2 WHERE id = ?3",
            params![unique, next_sort, id],
        )?;
    }

    Ok(())
}
