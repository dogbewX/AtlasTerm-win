//! Acceptance tests for the Sessions window's pure view model (spec 10 §2, job 057 criterion 1).
//!
//! Run with `cargo test -p atlasterm-core --test sessions_view`. Headless: no window, no clock,
//! no SQLite. The model filters and sorts `SessionRecord`s the registry already returned.
//!
//! Contract assumed (`crates/atlasterm-core/src/sessions_view/mod.rs`,
//! `atlasterm_core::sessions_view`):
//!
//! ```ignore
//! /// Injected time: `now` and local midnight of today, both unix seconds.
//! pub struct TimeContext { pub now: f64, pub start_of_today: f64 }
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
//! pub enum Scope { Open, Today, #[default] SevenDays, ThirtyDays, All }
//! impl Scope { pub const ALL: [Scope; 5]; pub fn label(self) -> &'static str; }
//! //   labels: "Open", "Today", "7 days", "30 days", "All"; filter on `last_active_at`
//! //   (Today >= start_of_today, 7/30 days >= now - N*86400); Open = `ended_at.is_none()`.
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum Column { Agent, Title, Workspace, Branch, Started, LastActive, State, Resumable, Panel }
//!
//! pub struct SessionRow { pub record: SessionRecord, pub dim_reason: Option<String>, .. }
//!
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub enum PickDecision { Resume, Move { pane_id: String }, Refuse(String) }
//! /// Ended + resumable -> Resume; open with a pane -> Move; otherwise Refuse(reason).
//! pub fn pick_decision(record: &SessionRecord) -> PickDecision;
//!
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub enum PickOutcome {
//!     Fill { slot: usize, session_id: String, close_window: bool, .. },
//!     Refused { reason: String },
//!     ..
//! }
//!
//! #[derive(Default)] pub struct SessionsView { .. }
//! impl SessionsView {
//!     pub fn new() -> Self;                              // scope 7 days, resumable-only off, no Panel
//!     pub fn from_config(cfg: &AppConfig) -> Self;       // restores the persisted Panel column
//!     pub fn apply_to(&self, cfg: &mut AppConfig);       // persists the Panel column in config.json
//!     pub fn set_search(&mut self, text: impl Into<String> /* or &str */);  // title/summary/cwd/id, case-insensitive
//!     pub fn set_agent_filter(&mut self, kind: Option<String /* or &str */>);   // agent_kind
//!     pub fn set_section_filter(&mut self, root: Option<String /* or &str */>); // workspace_root
//!     pub fn set_scope(&mut self, scope: Scope);
//!     pub fn scope(&self) -> Scope;
//!     pub fn set_resumable_only(&mut self, on: bool);    // ignored while picking (forced on)
//!     pub fn resumable_only(&self) -> bool;              // `SessionRecord::is_resumable`
//!     /// Header click: a new column sorts ascending, the same column again flips direction.
//!     /// Open rows always sort before ended rows; the default order is last active, newest first.
//!     pub fn click_header(&mut self, column: Column);
//!     pub fn toggle_panel_column(&mut self);             // header right-click
//!     pub fn panel_column_visible(&self) -> bool;
//!     pub fn columns(&self) -> Vec<Column>;              // 8 base columns (+ Panel when visible)
//!     pub fn rows(&self, records: &[SessionRecord], time: &TimeContext) -> Vec<SessionRow>;
//!     /// Slot-pick mode; `slot` is the 0-based grid slot index (banner shows slot + 1).
//!     pub fn begin_slot_pick(&mut self, slot: usize, opened_for_pick: bool);
//!     pub fn cancel_pick(&mut self);
//!     pub fn is_picking(&self) -> bool;
//!     pub fn pick_banner(&self) -> Option<String>;       // "Choose a session for slot N"
//!     pub fn pick(&mut self, record: &SessionRecord) -> PickOutcome;  // Fill ends pick mode
//! }
//!
//! #[derive(Default)] pub struct CommandsView { .. }
//! impl CommandsView {
//!     pub fn set_search(&mut self, text: impl Into<String> /* or &str */);  // command + output
//!     /// Newest first (`started_at` desc). Items expose `.record` (`ShellCommandWithSession`,
//!     /// owned or borrowed).
//!     pub fn rows(&self, commands: &[ShellCommandWithSession]) -> Vec<..>;
//! }
//! ```

#[path = "support/prefs.rs"]
mod support;

mod sessions_view {
    use crate::support::{config_store, temp_dir};
    use atlasterm_core::agents::AgentState;
    use atlasterm_core::config::AppConfig;
    use atlasterm_core::registry::types::{
        SessionEndReason, SessionRecord, ShellCommandRecord, ShellCommandWithSession,
    };
    use atlasterm_core::sessions_view::{
        pick_decision, Column, CommandsView, PickDecision, PickOutcome, Scope, SessionsView,
        TimeContext,
    };

    const NOW: f64 = 1_800_000_000.0;
    const HOUR: f64 = 3_600.0;
    const DAY: f64 = 86_400.0;
    const API: &str = r"C:\work\api";
    const WEB: &str = r"C:\work\web";

    fn time() -> TimeContext {
        TimeContext {
            now: NOW,
            start_of_today: NOW - 5.0 * HOUR,
        }
    }

    struct Spec {
        id: &'static str,
        kind: &'static str,
        title: &'static str,
        root: &'static str,
        ago: f64,
        open: bool,
        resumable: bool,
        pane: Option<&'static str>,
    }

    fn record(s: Spec) -> SessionRecord {
        let last = NOW - s.ago;
        let workspace_name = s.root.rsplit('\\').next().unwrap().to_string();
        SessionRecord {
            id: s.id.to_string(),
            agent_kind: s.kind.to_string(),
            session_ref: s.resumable.then(|| format!("ref-{}", s.id)),
            resume_command: s.resumable.then(|| {
                vec![
                    s.kind.to_string(),
                    "--resume".into(),
                    format!("ref-{}", s.id),
                ]
            }),
            launch_command: vec![s.kind.to_string()],
            workspace_name,
            workspace_root: s.root.to_string(),
            repo_root: Some(s.root.to_string()),
            branch_start: Some("main".into()),
            branch_last: Some(format!("agent/{}", s.id)),
            cwd: format!(r"{}\src\{}", s.root, s.id),
            pane_public_id: s.pane.map(str::to_string),
            title: Some(s.title.to_string()),
            summary: Some(format!("summary of {}", s.id)),
            started_at: last - 600.0,
            last_active_at: last,
            ended_at: (!s.open).then_some(last),
            last_state: if s.open {
                AgentState::Working
            } else {
                AgentState::Done
            },
            end_reason: (!s.open).then_some(SessionEndReason::Exited),
            times_resumed: 0,
            resumed_at: None,
            logging_disabled: false,
        }
    }

    /// Seven sessions across two sections and every scope bucket.
    fn fixture() -> Vec<SessionRecord> {
        vec![
            record(Spec {
                id: "ended-60d",
                kind: "claude",
                title: "Old spike",
                root: API,
                ago: 60.0 * DAY,
                open: false,
                resumable: true,
                pane: None,
            }),
            record(Spec {
                id: "open-a",
                kind: "claude",
                title: "Fix login",
                root: API,
                ago: 60.0,
                open: true,
                resumable: true,
                pane: Some("p1"),
            }),
            record(Spec {
                id: "ended-today",
                kind: "codex",
                title: "Refactor parser",
                root: WEB,
                ago: 2.0 * HOUR,
                open: false,
                resumable: true,
                pane: None,
            }),
            record(Spec {
                id: "ended-yesterday",
                kind: "claude",
                title: "Add tests",
                root: API,
                ago: 10.0 * HOUR,
                open: false,
                resumable: false,
                pane: None,
            }),
            record(Spec {
                id: "ended-5d",
                kind: "shell",
                title: "Bump deps",
                root: WEB,
                ago: 5.0 * DAY,
                open: false,
                resumable: true,
                pane: None,
            }),
            record(Spec {
                id: "open-b",
                kind: "shell",
                title: "Deploy staging",
                root: WEB,
                ago: 30.0,
                open: true,
                resumable: true,
                pane: Some("p2"),
            }),
            record(Spec {
                id: "ended-20d",
                kind: "gemini",
                title: "Migrate db",
                root: API,
                ago: 20.0 * DAY,
                open: false,
                resumable: true,
                pane: None,
            }),
        ]
    }

    fn ids(view: &SessionsView, records: &[SessionRecord]) -> Vec<String> {
        view.rows(records, &time())
            .iter()
            .map(|r| r.record.id.clone())
            .collect()
    }

    fn sorted(mut v: Vec<String>) -> Vec<String> {
        v.sort();
        v
    }

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| x.to_string()).collect()
    }

    fn all_scope() -> SessionsView {
        let mut view = SessionsView::new();
        view.set_scope(Scope::All);
        view
    }

    // ------------------------------------------------------------------ scope

    #[test]
    fn scope_labels_order_and_default() {
        let labels: Vec<String> = Scope::ALL.iter().map(|s| s.label().to_string()).collect();
        assert_eq!(labels, s(&["Open", "Today", "7 days", "30 days", "All"]));
        assert_eq!(Scope::default(), Scope::SevenDays);
        assert_eq!(SessionsView::new().scope(), Scope::SevenDays);
        assert!(!SessionsView::new().resumable_only());
    }

    #[test]
    fn open_scope_lists_only_open_sessions() {
        let mut view = SessionsView::new();
        view.set_scope(Scope::Open);
        assert_eq!(sorted(ids(&view, &fixture())), s(&["open-a", "open-b"]));
    }

    #[test]
    fn today_scope_uses_injected_local_midnight() {
        let mut view = SessionsView::new();
        view.set_scope(Scope::Today);
        assert_eq!(
            sorted(ids(&view, &fixture())),
            s(&["ended-today", "open-a", "open-b"])
        );
    }

    #[test]
    fn default_scope_is_last_seven_days() {
        let view = SessionsView::new();
        assert_eq!(
            sorted(ids(&view, &fixture())),
            s(&[
                "ended-5d",
                "ended-today",
                "ended-yesterday",
                "open-a",
                "open-b"
            ])
        );
    }

    #[test]
    fn thirty_days_and_all_scopes_widen_the_window() {
        let mut view = SessionsView::new();
        view.set_scope(Scope::ThirtyDays);
        let thirty = ids(&view, &fixture());
        assert!(thirty.contains(&"ended-20d".to_string()));
        assert!(!thirty.contains(&"ended-60d".to_string()));
        assert_eq!(thirty.len(), 6);

        view.set_scope(Scope::All);
        assert_eq!(ids(&view, &fixture()).len(), 7);
    }

    // ---------------------------------------------------------------- filters

    #[test]
    fn agent_filter_matches_agent_kind() {
        let mut view = all_scope();
        view.set_agent_filter(Some("claude".into()));
        assert_eq!(
            sorted(ids(&view, &fixture())),
            s(&["ended-60d", "ended-yesterday", "open-a"])
        );
        view.set_agent_filter(Some("shell".into()));
        assert_eq!(sorted(ids(&view, &fixture())), s(&["ended-5d", "open-b"]));
        view.set_agent_filter(None);
        assert_eq!(ids(&view, &fixture()).len(), 7);
    }

    #[test]
    fn section_filter_matches_workspace_root() {
        let mut view = all_scope();
        view.set_section_filter(Some(WEB.into()));
        assert_eq!(
            sorted(ids(&view, &fixture())),
            s(&["ended-5d", "ended-today", "open-b"])
        );
        view.set_section_filter(None);
        assert_eq!(ids(&view, &fixture()).len(), 7);
    }

    #[test]
    fn search_covers_title_summary_cwd_and_session_id_case_insensitively() {
        let records = fixture();
        let mut view = all_scope();

        view.set_search("REFACTOR");
        assert_eq!(ids(&view, &records), s(&["ended-today"]), "title");

        view.set_search("summary of ended-20d");
        assert_eq!(ids(&view, &records), s(&["ended-20d"]), "summary");

        view.set_search(r"src\ended-5d");
        assert_eq!(ids(&view, &records), s(&["ended-5d"]), "cwd");

        view.set_search("open-b");
        assert_eq!(ids(&view, &records), s(&["open-b"]), "session id");

        view.set_search("no such text anywhere");
        assert!(ids(&view, &records).is_empty());

        view.set_search("   ");
        assert_eq!(
            ids(&view, &records).len(),
            7,
            "blank search shows everything"
        );
    }

    #[test]
    fn filters_combine() {
        let mut view = all_scope();
        view.set_agent_filter(Some("claude".into()));
        view.set_section_filter(Some(API.into()));
        view.set_search("tests");
        assert_eq!(ids(&view, &fixture()), s(&["ended-yesterday"]));
        view.set_resumable_only(true);
        assert!(ids(&view, &fixture()).is_empty());
    }

    #[test]
    fn resumable_only_hides_non_resumable_rows() {
        let records = fixture();
        let mut view = all_scope();
        view.set_resumable_only(true);
        assert!(view.resumable_only());
        let shown = ids(&view, &records);
        assert!(!shown.contains(&"ended-yesterday".to_string()));
        assert_eq!(shown.len(), 6);
        for row in view.rows(&records, &time()) {
            assert!(row.record.is_resumable(), "{}", row.record.id);
        }
        view.set_resumable_only(false);
        assert_eq!(ids(&view, &records).len(), 7);
    }

    // ------------------------------------------------------------------- sort

    #[test]
    fn default_order_is_open_first_then_last_active_newest_first() {
        assert_eq!(
            ids(&all_scope(), &fixture()),
            s(&[
                "open-b",
                "open-a",
                "ended-today",
                "ended-yesterday",
                "ended-5d",
                "ended-20d",
                "ended-60d",
            ])
        );
    }

    #[test]
    fn title_header_click_sorts_ascending_then_descending_keeping_open_first() {
        let records = fixture();
        let mut view = all_scope();
        view.click_header(Column::Title);
        assert_eq!(
            ids(&view, &records),
            s(&[
                "open-b",          // Deploy staging
                "open-a",          // Fix login
                "ended-yesterday", // Add tests
                "ended-5d",        // Bump deps
                "ended-20d",       // Migrate db
                "ended-60d",       // Old spike
                "ended-today",     // Refactor parser
            ])
        );

        view.click_header(Column::Title);
        assert_eq!(
            ids(&view, &records),
            s(&[
                "open-a",
                "open-b",
                "ended-today",
                "ended-60d",
                "ended-20d",
                "ended-5d",
                "ended-yesterday",
            ])
        );
    }

    #[test]
    fn started_header_click_sorts_oldest_first_and_a_new_column_resets_to_ascending() {
        let records = fixture();
        let mut view = all_scope();
        view.click_header(Column::Started);
        assert_eq!(
            ids(&view, &records),
            s(&[
                "open-a",
                "open-b",
                "ended-60d",
                "ended-20d",
                "ended-5d",
                "ended-yesterday",
                "ended-today",
            ])
        );
        view.click_header(Column::Started); // flip to descending
        view.click_header(Column::Title); // new column -> ascending
        assert_eq!(ids(&view, &records)[2], "ended-yesterday");
    }

    #[test]
    fn open_rows_stay_first_for_every_sortable_column() {
        let records = fixture();
        for column in [
            Column::Agent,
            Column::Title,
            Column::Workspace,
            Column::Branch,
            Column::Started,
            Column::LastActive,
            Column::State,
            Column::Resumable,
        ] {
            let mut view = all_scope();
            for _ in 0..2 {
                view.click_header(column);
                let rows = view.rows(&records, &time());
                assert_eq!(rows.len(), 7, "{column:?}");
                let first_ended = rows.iter().position(|r| !r.record.is_open()).unwrap();
                assert!(
                    rows[first_ended..].iter().all(|r| !r.record.is_open()),
                    "{column:?}: open rows must sort before ended rows"
                );
                assert_eq!(first_ended, 2, "{column:?}");
            }
        }
    }

    // ------------------------------------------------------------ Panel column

    #[test]
    fn panel_column_is_hidden_by_default_and_toggled_by_header_right_click() {
        let mut view = SessionsView::new();
        assert!(!view.panel_column_visible());
        assert_eq!(
            view.columns(),
            vec![
                Column::Agent,
                Column::Title,
                Column::Workspace,
                Column::Branch,
                Column::Started,
                Column::LastActive,
                Column::State,
                Column::Resumable,
            ]
        );
        view.toggle_panel_column();
        assert!(view.panel_column_visible());
        assert!(view.columns().contains(&Column::Panel));
        assert_eq!(view.columns().len(), 9);
        view.toggle_panel_column();
        assert!(!view.columns().contains(&Column::Panel));
    }

    #[test]
    fn panel_column_defaults_off_from_a_fresh_config() {
        assert!(!SessionsView::from_config(&AppConfig::default()).panel_column_visible());
    }

    #[test]
    fn panel_column_choice_persists_in_config_json() {
        let dir = temp_dir("sessions-view-panel");
        let path = dir.join("config.json");
        let store = config_store(&path);

        let mut view = SessionsView::from_config(&store.load());
        view.toggle_panel_column();
        store.update(|cfg| view.apply_to(cfg)).expect("save config");
        assert!(path.exists(), "config.json written");

        let reopened = SessionsView::from_config(&config_store(&path).load());
        assert!(
            reopened.panel_column_visible(),
            "Panel restored after reload"
        );

        let mut view = reopened;
        view.toggle_panel_column();
        store.update(|cfg| view.apply_to(cfg)).expect("save config");
        assert!(!SessionsView::from_config(&config_store(&path).load()).panel_column_visible());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn panel_persistence_keeps_other_settings() {
        let mut cfg = AppConfig {
            font_size: 17,
            ..AppConfig::default()
        };
        let mut view = SessionsView::from_config(&cfg);
        view.toggle_panel_column();
        view.apply_to(&mut cfg);
        assert_eq!(cfg.font_size, 17);
        assert!(SessionsView::from_config(&cfg).panel_column_visible());
    }

    // -------------------------------------------------------------- slot pick

    fn find(records: &[SessionRecord], id: &str) -> SessionRecord {
        records.iter().find(|r| r.id == id).unwrap().clone()
    }

    #[test]
    fn pick_decision_rules() {
        let records = fixture();
        assert_eq!(
            pick_decision(&find(&records, "ended-today")),
            PickDecision::Resume
        );
        assert_eq!(
            pick_decision(&find(&records, "ended-5d")),
            PickDecision::Resume,
            "shells resume"
        );
        assert_eq!(
            pick_decision(&find(&records, "open-a")),
            PickDecision::Move {
                pane_id: "p1".into()
            }
        );
        match pick_decision(&find(&records, "ended-yesterday")) {
            PickDecision::Refuse(reason) => {
                assert!(reason.to_lowercase().contains("resumable"), "{reason}")
            }
            other => panic!("expected Refuse, got {other:?}"),
        }
    }

    #[test]
    fn slot_pick_shows_banner_and_forces_resumable_only() {
        let mut view = all_scope();
        assert!(!view.is_picking());
        assert_eq!(view.pick_banner(), None);

        view.begin_slot_pick(1, true);
        assert!(view.is_picking());
        assert_eq!(
            view.pick_banner().as_deref(),
            Some("Choose a session for slot 2")
        );
        assert!(view.resumable_only());

        view.set_resumable_only(false);
        assert!(
            view.resumable_only(),
            "resumable-only is forced on while picking"
        );

        view.cancel_pick();
        assert!(!view.is_picking());
        assert_eq!(view.pick_banner(), None);
        assert!(
            !view.resumable_only(),
            "leaving pick mode restores the default"
        );
    }

    #[test]
    fn slot_pick_dims_unpickable_rows_with_a_reason() {
        let records = fixture();
        let mut view = all_scope();
        assert!(
            view.rows(&records, &time())
                .iter()
                .all(|r| r.dim_reason.is_none()),
            "nothing is dimmed outside pick mode"
        );

        view.begin_slot_pick(0, false);
        let rows = view.rows(&records, &time());
        assert!(!rows.is_empty());
        for row in &rows {
            let refused = matches!(pick_decision(&row.record), PickDecision::Refuse(_));
            assert_eq!(row.dim_reason.is_some(), refused, "{}", row.record.id);
            if let Some(reason) = &row.dim_reason {
                assert!(!reason.trim().is_empty());
            }
        }
        // The non-resumable row is either filtered out or dimmed; never pickable-looking.
        if let Some(row) = rows.iter().find(|r| r.record.id == "ended-yesterday") {
            assert!(row.dim_reason.is_some());
        }
        assert!(rows
            .iter()
            .any(|r| r.record.id == "ended-today" && r.dim_reason.is_none()));
    }

    #[test]
    fn picking_a_resumable_row_fills_the_slot_and_closes_a_window_opened_for_the_pick() {
        let records = fixture();
        let mut view = all_scope();
        view.begin_slot_pick(2, true);
        match view.pick(&find(&records, "ended-today")) {
            PickOutcome::Fill {
                slot,
                session_id,
                close_window,
                ..
            } => {
                assert_eq!(slot, 2);
                assert_eq!(session_id, "ended-today");
                assert!(close_window);
            }
            other => panic!("expected Fill, got {other:?}"),
        }
        assert!(!view.is_picking(), "a fill ends pick mode");
        assert!(!view.resumable_only());
    }

    #[test]
    fn picking_in_an_already_open_window_keeps_it_open() {
        let records = fixture();
        let mut view = all_scope();
        view.begin_slot_pick(0, false);
        match view.pick(&find(&records, "open-a")) {
            PickOutcome::Fill {
                slot,
                session_id,
                close_window,
                ..
            } => {
                assert_eq!(slot, 0);
                assert_eq!(session_id, "open-a");
                assert!(!close_window);
            }
            other => panic!("expected Fill, got {other:?}"),
        }
        assert!(!view.is_picking());
    }

    #[test]
    fn picking_a_non_resumable_row_is_refused_and_stays_in_pick_mode() {
        let records = fixture();
        let mut view = all_scope();
        view.begin_slot_pick(3, true);
        match view.pick(&find(&records, "ended-yesterday")) {
            PickOutcome::Refused { reason } => assert!(!reason.trim().is_empty()),
            other => panic!("expected Refused, got {other:?}"),
        }
        assert!(view.is_picking());
        assert_eq!(
            view.pick_banner().as_deref(),
            Some("Choose a session for slot 4")
        );
    }

    // --------------------------------------------------------------- Commands

    fn command(
        id: i64,
        started_ago: f64,
        text: &str,
        output: Option<&str>,
    ) -> ShellCommandWithSession {
        ShellCommandWithSession {
            record: ShellCommandRecord {
                id,
                session_id: format!("s{id}"),
                seq: id,
                started_at: NOW - started_ago,
                ended_at: Some(NOW - started_ago + 2.0),
                cwd: API.to_string(),
                command: text.to_string(),
                exit_code: Some(0),
                output: output.map(str::to_string),
                output_bytes: output.map_or(0, |o| o.len() as i64),
                truncated: false,
            },
            session_title: Some(format!("session {id}")),
            agent_kind: Some("shell".into()),
            workspace_name: Some("api".into()),
        }
    }

    fn commands() -> Vec<ShellCommandWithSession> {
        vec![
            command(1, 300.0, "cargo build", Some("Compiling atlasterm-core")),
            command(2, 10.0, "git status", Some("On branch main")),
            command(3, 3_000.0, "make test", Some("error: Cargo.lock missing")),
            command(4, 60.0, "Cargo Test --workspace", None),
        ]
    }

    fn command_ids(view: &CommandsView, cmds: &[ShellCommandWithSession]) -> Vec<i64> {
        view.rows(cmds).iter().map(|r| r.record.id).collect()
    }

    #[test]
    fn commands_tab_lists_newest_first() {
        let view = CommandsView::default();
        assert_eq!(command_ids(&view, &commands()), vec![2, 4, 1, 3]);
    }

    #[test]
    fn commands_search_matches_command_and_output_case_insensitively() {
        let cmds = commands();
        let mut view = CommandsView::default();

        view.set_search("cargo");
        assert_eq!(
            command_ids(&view, &cmds),
            vec![4, 1, 3],
            "command text and output"
        );

        view.set_search("ON BRANCH");
        assert_eq!(command_ids(&view, &cmds), vec![2], "output only");

        view.set_search("nothing matches this");
        assert!(command_ids(&view, &cmds).is_empty());

        view.set_search("");
        assert_eq!(command_ids(&view, &cmds), vec![2, 4, 1, 3]);
    }
}
