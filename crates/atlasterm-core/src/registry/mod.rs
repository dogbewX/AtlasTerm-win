//! SQLite WAL registry, command log store, saved commands store, and resume targeting.

pub mod command_log_store;
pub mod migrations;
pub mod resume_target;
pub mod saved_command_store;
pub mod session_registry;
pub mod types;

pub use command_log_store::CommandLogStore;
pub use migrations::{run_migrations, LATEST_VERSION};
pub use resume_target::ResumeTargetResolver;
pub use saved_command_store::SavedCommandStore;
pub use session_registry::{unix_now_secs, RegistryLookupError, SessionRegistry};
pub use types::{
    CommandLogLimits, RankedCommand, ResumeTarget, SavedCommand, SavedCommandScope, SessionEndReason,
    SessionQuery, SessionRecord, SessionWorkspaceInfo, ShellCommandRecord,
    ShellCommandWithSession, SHELL_KIND,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{bundled_manifests, AgentState};
    use crate::command_log::{CapturedOutput, CommandLogEvent, SECRET_MASK};
    use crate::session::{Session, Workspace};
    use rusqlite::Connection;
    use std::collections::HashSet;

    fn sample_workspace() -> SessionWorkspaceInfo {
        SessionWorkspaceInfo {
            name: "AtlasTerm-win".into(),
            root: "C:\\Workspace\\AtlasTerm-win".into(),
            repo_root: Some("C:\\Workspace\\AtlasTerm-win".into()),
            branch: Some("main".into()),
        }
    }

    #[test]
    fn migrations_apply_v1_to_v4_and_rehome_session_saved_commands() {
        let mut conn = Connection::open_in_memory().expect("open memory");
        // Seed up to v3 manually by running v1..v4, then verify idempotency and v4 rehoming logic.
        run_migrations(&mut conn, false).expect("migrate");
        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .expect("version");
        assert_eq!(version, LATEST_VERSION);
        // Running again is a no-op.
        run_migrations(&mut conn, false).expect("idempotent migrate");

        // Verify v4 re-homing from v3 state.
        let mut conn2 = Connection::open_in_memory().expect("open memory 2");
        run_migrations(&mut conn2, false).expect("init");
        conn2
            .execute("DROP INDEX shell_commands_trimmed_command_started", [])
            .expect("drop v5 index");
        conn2
            .pragma_update(None, "user_version", 3)
            .expect("set v3");
        conn2
            .execute(
                "INSERT INTO saved_commands (id, scope, owner, name, text, sort, created_at, updated_at)
                 VALUES ('a', 'all', NULL, 'Build', 'cargo build', 0, 1.0, 1.0),
                        ('b', 'session', 'sess-1', 'build', 'cargo test', 0, 2.0, 2.0)",
                [],
            )
            .expect("insert");
        run_migrations(&mut conn2, false).expect("run v4");
        let (scope, owner, name): (String, Option<String>, String) = conn2
            .query_row(
                "SELECT scope, owner, name FROM saved_commands WHERE id = 'b'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("query b");
        assert_eq!(scope, "all");
        assert_eq!(owner, None);
        assert_eq!(name, "build 2");
    }

    #[test]
    fn command_log_store_redacts_queries_dedupes_recent_and_prunes() {
        let reg = SessionRegistry::in_memory(CommandLogLimits {
            max_commands: 3,
            max_output_bytes: 1024,
        })
        .expect("registry");
        let ws = sample_workspace();
        let sess = reg.shell_started(
            "pane-1",
            Some("pane-1"),
            &["pwsh.exe".into()],
            &ws,
            &ws.root,
            Some("PowerShell 7"),
            false,
            100.0,
        );

        let log = reg.command_log();
        for (idx, cmd) in [
            "cargo test",
            "export TOKEN=ghp_123456789012345678901234567890123456",
            "cargo test",
            "git status",
        ]
        .iter()
        .enumerate()
        {
            let t = 110.0 + idx as f64 * 10.0;
            log.append(
                &CommandLogEvent::CommandStarted {
                    cmd: Some((*cmd).to_string()),
                    cwd: Some(ws.root.clone()),
                    at: t,
                },
                &sess,
                true,
            );
            log.append(
                &CommandLogEvent::CommandEnded {
                    exit_code: Some(if idx == 1 { 1 } else { 0 }),
                    at: t + 1.5,
                    output: CapturedOutput {
                        text: format!("out {idx}"),
                        total_bytes: 5,
                        truncated: false,
                        head_bytes: 64,
                        tail_bytes: 64,
                    },
                },
                &sess,
                true,
            );
        }

        let all = log.commands(&sess, 20, None, None);
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].command, "git status");
        assert!(all[2].command.contains(SECRET_MASK));
        assert!(!all[2].command.contains("ghp_"));

        let unique = log.recent_unique_commands(&sess, 10);
        assert_eq!(unique.len(), 3);
        assert_eq!(unique[0].command, "git status");
        assert_eq!(unique[1].command, "cargo test");

        let hits = log.search("out 3", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].record.command, "git status");
        assert_eq!(hits[0].workspace_name.as_deref(), Some("AtlasTerm-win"));

        let deleted = log.prune();
        assert_eq!(deleted, 1);
        assert_eq!(log.count(), 3);
    }

    #[test]
    fn command_log_skips_sessions_with_logging_disabled() {
        let reg = SessionRegistry::in_memory(CommandLogLimits::default()).expect("registry");
        let ws = sample_workspace();
        let sess = reg.shell_started(
            "pane-1",
            Some("pane-1"),
            &["pwsh.exe".into()],
            &ws,
            &ws.root,
            None,
            true,
            10.0,
        );
        reg.command_log().append(
            &CommandLogEvent::CommandStarted {
                cmd: Some("echo hi".into()),
                cwd: Some(ws.root.clone()),
                at: 11.0,
            },
            &sess,
            true,
        );
        assert_eq!(reg.command_log().count(), 0);
    }

    #[test]
    fn saved_commands_crud_dedup_move_reorder_and_seed_once() {
        let reg = SessionRegistry::in_memory(CommandLogLimits::default()).expect("registry");
        let saved = reg.saved_commands();

        let a = saved.save(SavedCommand {
            id: String::new(),
            scope: SavedCommandScope::Session,
            owner: Some("sess-1".into()),
            name: "Build".into(),
            text: "cargo build".into(),
            sort: 0,
            created_at: 0.0,
            updated_at: 0.0,
            source_command_id: Some(42),
        });
        let b = saved.save(SavedCommand {
            id: String::new(),
            scope: SavedCommandScope::Session,
            owner: Some("sess-1".into()),
            name: "build".into(),
            text: "cargo test".into(),
            sort: 0,
            created_at: 0.0,
            updated_at: 0.0,
            source_command_id: None,
        });
        assert_eq!(b.name, "build 2");
        assert!(saved.is_saved(42));
        assert!(saved.saved_ids_for_session("sess-1").contains(&42));

        let moved = saved
            .move_scope(&a.id, SavedCommandScope::Section, Some("sec-1".into()))
            .expect("moved");
        assert_eq!(moved.scope, SavedCommandScope::Section);
        assert_eq!(moved.source_command_id, Some(42));

        let visible = saved.list(Some("sess-1"), Some("sec-1"), Some("claude"));
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].id, b.id); // session comes before section
        assert_eq!(visible[1].id, a.id);

        let mut seeded = HashSet::new();
        let manifests = bundled_manifests().expect("bundled manifests");
        let first_seed = saved.seed_if_needed("claude", &manifests, &mut seeded);
        assert!(!first_seed.is_empty());
        let second_seed = saved.seed_if_needed("claude", &manifests, &mut seeded);
        assert!(second_seed.is_empty());
    }

    #[test]
    fn session_registry_coalesces_states_merges_refs_and_resolves_resume_targets() {
        let reg = SessionRegistry::in_memory(CommandLogLimits::default()).expect("registry");
        let ws = sample_workspace();

        let id = reg.agent_started(
            "pane-a",
            Some("pane-a"),
            "claude",
            &["claude".into()],
            &ws,
            &ws.root,
            100.0,
        );
        reg.input_observed("pane-a", "Fix the WebGL context leak");
        reg.state_changed("pane-a", AgentState::Working, Some("main".into()), 101.0);
        let writes_after_first = reg.write_count();
        // Within 5s coalesce window: no immediate DB write.
        reg.state_changed("pane-a", AgentState::Blocked, Some("main".into()), 103.0);
        assert_eq!(reg.write_count(), writes_after_first);

        reg.session_reported(
            "pane-a",
            "claude",
            "sess-abc-123",
            Some(vec!["claude".into(), "--resume".into(), "sess-abc-123".into()]),
        );

        let rec = reg.get(&id).expect("record");
        assert_eq!(rec.title.as_deref(), Some("Fix the WebGL context leak"));
        assert_eq!(rec.last_state, AgentState::Blocked);
        assert!(rec.is_resumable());

        // End session -> shows up in recent_resumable.
        reg.agent_ended("pane-a", SessionEndReason::Exited, 200.0);
        let recent = reg.recent_resumable(5);
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].id, id);

        // ResumeTargetResolver checks.
        let mut session = Session {
            version: 2,
            workspaces: vec![Workspace {
                id: "ws-1".into(),
                name: "AtlasTerm-win".into(),
                root: "c:\\workspace\\atlasterm-win".into(),
                repo_root: None,
                is_worktree: false,
                branch: None,
                tabs: Vec::new(),
                selected_tab_id: None,
                collapsed_in_sidebar: false,
                pinned: true,
                logging_disabled: false,
                number: None,
                next_tab_number: None,
                next_pane_number: None,
                worktree_bootstrap: None,
            }],
            focused_workspace_id: Some("ws-1".into()),
            sidebar_visible: true,
            inspector_visible: true,
            default_folder: Some(ws.root.clone()),
            next_workspace_number: None,
        };
        let ended_rec = reg.get(&id).expect("ended");
        assert_eq!(
            ResumeTargetResolver::resolve(&ended_rec, &session, |_| true),
            ResumeTarget::NewTab {
                workspace_id: "ws-1".into()
            }
        );

        session.workspaces.clear();
        assert_eq!(
            ResumeTargetResolver::resolve(&ended_rec, &session, |_| true),
            ResumeTarget::NewWorkspace {
                root: ws.root.clone()
            }
        );
        assert_eq!(
            ResumeTargetResolver::resolve(&ended_rec, &session, |_| false),
            ResumeTarget::MissingRoot {
                root: ws.root.clone()
            }
        );
    }

    fn run_cmd(log: &CommandLogStore, session: &str, cmd: &str, output: &str, at: f64) {
        log.append(
            &CommandLogEvent::CommandStarted {
                cmd: Some(cmd.to_string()),
                cwd: Some("C:\\w".into()),
                at,
            },
            session,
            true,
        );
        log.append(
            &CommandLogEvent::CommandEnded {
                exit_code: Some(0),
                at: at + 0.5,
                output: CapturedOutput {
                    text: output.to_string(),
                    total_bytes: output.len(),
                    truncated: false,
                    head_bytes: 64,
                    tail_bytes: 64,
                },
            },
            session,
            true,
        );
    }

    #[test]
    fn migrations_v5_adds_trimmed_command_index_and_upgrades_v4() {
        let index_exists = |conn: &Connection| -> bool {
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='shell_commands_trimmed_command_started'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .expect("sqlite_master")
                == 1
        };
        let version = |conn: &Connection| -> i32 {
            conn.query_row("PRAGMA user_version", [], |r| r.get(0)).expect("version")
        };

        let mut fresh = Connection::open_in_memory().expect("open");
        run_migrations(&mut fresh, false).expect("migrate");
        assert_eq!(version(&fresh), 5);
        assert!(index_exists(&fresh));

        let mut old = Connection::open_in_memory().expect("open");
        run_migrations(&mut old, false).expect("migrate");
        old.execute("DROP INDEX shell_commands_trimmed_command_started", [])
            .expect("drop index");
        old.execute(
            "INSERT INTO shell_commands (session_id, seq, started_at, command) VALUES ('s', 1, 1.0, 'ls')",
            [],
        )
        .expect("insert row");
        old.pragma_update(None, "user_version", 4).expect("set v4");
        assert!(!index_exists(&old));
        run_migrations(&mut old, false).expect("upgrade");
        assert_eq!(version(&old), 5);
        assert!(index_exists(&old));
        let rows: i64 = old
            .query_row("SELECT COUNT(*) FROM shell_commands", [], |r| r.get(0))
            .expect("count");
        assert_eq!(rows, 1);
    }

    #[test]
    fn ranked_unique_commands_ranks_groups_across_sessions() {
        let reg = SessionRegistry::in_memory(CommandLogLimits {
            max_commands: 1000,
            max_output_bytes: 1 << 20,
        })
        .expect("registry");
        let log = reg.command_log();

        // 12 runs of "cargo test" across two sessions (oldest first), spaced from t=100.
        for i in 0..12 {
            let sess = if i % 2 == 0 { "s1" } else { "s2" };
            let out = if i == 0 { "needle_100% done" } else { "ok" };
            run_cmd(log, sess, "cargo test", out, 100.0 + i as f64);
        }
        // 10 runs of "npm run build", newer than the last cargo run.
        for i in 0..10 {
            run_cmd(log, "s1", "npm run build", "ok", 200.0 + i as f64);
        }
        // 3 runs of "git status" (padded variant groups with trimmed) and a single "ls".
        run_cmd(log, "s1", " git status ", "ok", 300.0);
        run_cmd(log, "s2", "git status", "ok", 301.0);
        run_cmd(log, "s1", "git status", "ok", 302.0);
        run_cmd(log, "s1", "ls", "ok", 400.0);
        run_cmd(log, "s1", "   ", "ok", 401.0);

        let ranked = log.ranked_unique_commands(10, None);
        let names: Vec<&str> = ranked.iter().map(|r| r.command.as_str()).collect();
        assert_eq!(names, ["npm run build", "cargo test", "git status", "ls"]);
        let counts: Vec<usize> = ranked.iter().map(|r| r.count).collect();
        assert_eq!(counts, [10, 12, 3, 1]);
        assert_eq!(ranked[1].last_run.started_at, 111.0);
        assert_eq!(ranked[2].last_run.started_at, 302.0);

        // Group count and newest run survive a match only present in the oldest run's output.
        let matched = log.ranked_unique_commands(10, Some("needle_100%"));
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].command, "cargo test");
        assert_eq!(matched[0].count, 12);
        assert_eq!(matched[0].last_run.started_at, 111.0);

        // `%` and `_` are literal.
        assert!(log.ranked_unique_commands(10, Some("needle%100")).is_empty());
        assert!(log.ranked_unique_commands(10, Some("needle 100")).is_empty());
        assert_eq!(log.ranked_unique_commands(10, Some("  git  ")).len(), 1);

        assert_eq!(log.ranked_unique_commands(2, None).len(), 2);
    }

    #[test]
    fn search_filtered_restricts_to_session() {
        let reg = SessionRegistry::in_memory(CommandLogLimits {
            max_commands: 1000,
            max_output_bytes: 1 << 20,
        })
        .expect("registry");
        let log = reg.command_log();
        run_cmd(log, "s1", "echo one", "hit", 10.0);
        run_cmd(log, "s2", "echo two", "hit", 20.0);
        run_cmd(log, "s1", "echo three", "miss", 30.0);

        let only_s1 = log.search_filtered("", Some("s1"), 50);
        assert_eq!(only_s1.len(), 2);
        assert!(only_s1.iter().all(|r| r.record.session_id == "s1"));
        let hit_s2 = log.search_filtered("hit", Some("s2"), 50);
        assert_eq!(hit_s2.len(), 1);
        assert_eq!(hit_s2[0].record.command, "echo two");

        let none: Vec<i64> = log.search_filtered("hit", None, 50).iter().map(|r| r.record.id).collect();
        let plain: Vec<i64> = log.search("hit", 50).iter().map(|r| r.record.id).collect();
        assert_eq!(none, plain);
        assert_eq!(none.len(), 2);
    }
}
