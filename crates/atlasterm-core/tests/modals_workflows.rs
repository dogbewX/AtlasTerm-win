//! Acceptance tests for the workflow modals: New/Remove Section, New Agent, New/Remove Worktree
//! (spec 10 §1.4, criterion 3).
//!
//! Run with `cargo test -p atlasterm-core --test modals_workflows`.
//!
//! Contract (all pure, no filesystem/clock access; the clock is injected via `modals::Clock`):
//! - `section::NewSectionModal::new(default_folder)` / `::from_folder_drop(path, default_folder)`;
//!   `handle(NewSectionIntent)` -> `NewSectionOutcome::{None, RequestPick, Create{name, folder}, Cancel}`.
//! - `section::RemoveSectionModal::new(section_id, sections, session_count, saved_command_count)`
//!   -> `Result<_, RemoveSectionError>`; `Submit` -> `RemoveSectionOutcome::Remove{..}`.
//! - `new_agent::NewAgentModal::new(manifests, cwd, overrides, style)` (+ `.with_slot(n)`);
//!   `preview()` is the launch command; `Submit` -> `NewAgentOutcome::Launch(NewAgentRequest)`.
//! - `worktree::NewWorktreeModal::new(repos, launch_agent, &dyn Clock)`;
//!   `worktree::RemoveWorktreeModal::new(path, dirty_count)`.

mod modals_workflows {
    use atlasterm_core::agents::manifest::{bundled_manifests, AgentManifest};
    use atlasterm_core::agents::resume::{build_launch_command, format_command, ShellQuotingStyle};
    use atlasterm_core::git::bootstrap::{BootstrapAction, BootstrapPlan, SkipReason};
    use atlasterm_core::modals::new_agent::{
        AgentChoice, NewAgentIntent, NewAgentModal, NewAgentOutcome, Placement,
    };
    use atlasterm_core::modals::section::{
        NewSectionIntent, NewSectionModal, NewSectionOutcome, RemoveSectionError,
        RemoveSectionIntent, RemoveSectionModal, RemoveSectionOutcome, SavedCommandPolicy,
        SectionChoice,
    };
    use atlasterm_core::modals::worktree::{
        suggested_branch, NewWorktreeIntent, NewWorktreeModal, NewWorktreeOutcome,
        RemoveWorktreeIntent, RemoveWorktreeModal, RemoveWorktreeOutcome,
    };
    use atlasterm_core::modals::{Clock, ModalKey};
    use chrono::{NaiveDate, NaiveDateTime};
    use std::collections::HashMap;
    use std::path::PathBuf;

    const DEFAULT_FOLDER: &str = r"C:\Users\dev";

    struct FixedClock(NaiveDateTime);
    impl Clock for FixedClock {
        fn now(&self) -> NaiveDateTime {
            self.0
        }
    }

    fn clock() -> FixedClock {
        FixedClock(
            NaiveDate::from_ymd_opt(2026, 12, 17)
                .unwrap()
                .and_hms_opt(9, 5, 42)
                .unwrap(),
        )
    }

    fn manifests() -> Vec<AgentManifest> {
        bundled_manifests().expect("bundled manifests parse")
    }

    fn sections(ids: &[&str]) -> Vec<SectionChoice> {
        ids.iter()
            .map(|id| SectionChoice {
                id: (*id).to_string(),
                name: format!("Section {id}"),
            })
            .collect()
    }

    // ================================================================ New Section

    #[test]
    fn new_section_enter_creates_with_trimmed_name_and_default_folder() {
        let mut modal = NewSectionModal::new(DEFAULT_FOLDER);
        assert!(!modal.can_create(), "empty name disables Create");
        modal.handle(NewSectionIntent::SetName("  Backend  ".into()));
        assert!(modal.can_create());
        assert_eq!(modal.folder(), DEFAULT_FOLDER);
        let out = modal.handle(NewSectionIntent::Key(ModalKey::Enter));
        assert_eq!(
            out,
            NewSectionOutcome::Create {
                name: "Backend".into(),
                folder: DEFAULT_FOLDER.into(),
            }
        );
    }

    #[test]
    fn new_section_empty_or_whitespace_name_disables_create() {
        for name in ["", "   ", "\t", " \u{3000} "] {
            let mut modal = NewSectionModal::new(DEFAULT_FOLDER);
            modal.handle(NewSectionIntent::SetName(name.into()));
            assert!(!modal.can_create(), "{name:?} must disable Create");
            assert_eq!(
                modal.handle(NewSectionIntent::Key(ModalKey::Enter)),
                NewSectionOutcome::None
            );
            assert_eq!(
                modal.handle(NewSectionIntent::Submit),
                NewSectionOutcome::None
            );
        }
    }

    #[test]
    fn new_section_esc_and_cancel_cancel() {
        let mut modal = NewSectionModal::new(DEFAULT_FOLDER);
        modal.handle(NewSectionIntent::SetName("Web".into()));
        assert_eq!(
            modal.handle(NewSectionIntent::Key(ModalKey::Escape)),
            NewSectionOutcome::Cancel
        );
        let mut modal = NewSectionModal::new(DEFAULT_FOLDER);
        assert_eq!(
            modal.handle(NewSectionIntent::Cancel),
            NewSectionOutcome::Cancel
        );
    }

    #[test]
    fn new_section_choose_folder_then_back_to_default() {
        let mut modal = NewSectionModal::new(DEFAULT_FOLDER);
        modal.handle(NewSectionIntent::SetName("Infra".into()));
        assert_eq!(
            modal.handle(NewSectionIntent::ChooseFolder),
            NewSectionOutcome::RequestPick
        );
        modal.handle(NewSectionIntent::FolderPicked(Some(r"D:\infra".into())));
        assert_eq!(modal.folder(), r"D:\infra");
        assert!(!modal.uses_default_folder());

        // A cancelled picker keeps the previous choice.
        modal.handle(NewSectionIntent::ChooseFolder);
        modal.handle(NewSectionIntent::FolderPicked(None));
        assert_eq!(modal.folder(), r"D:\infra");

        modal.handle(NewSectionIntent::UseDefaultFolder);
        assert!(modal.uses_default_folder());
        assert_eq!(modal.folder(), DEFAULT_FOLDER);

        modal.handle(NewSectionIntent::ChooseFolder);
        modal.handle(NewSectionIntent::FolderPicked(Some(r"D:\infra".into())));
        assert_eq!(
            modal.handle(NewSectionIntent::Submit),
            NewSectionOutcome::Create {
                name: "Infra".into(),
                folder: r"D:\infra".into(),
            }
        );
    }

    #[test]
    fn folder_drop_prefills_folder_and_basename() {
        let cases = [
            (r"C:\code\atlas-term", "atlas-term"),
            (r"C:\code\atlas-term\", "atlas-term"),
            ("C:/code/web app", "web app"),
            (r"\\server\share\proj", "proj"),
        ];
        for (path, expected) in cases {
            let mut modal = NewSectionModal::from_folder_drop(path, DEFAULT_FOLDER);
            assert_eq!(modal.name(), expected, "name from {path}");
            assert!(!modal.uses_default_folder());
            assert!(modal.can_create());
            match modal.handle(NewSectionIntent::Key(ModalKey::Enter)) {
                NewSectionOutcome::Create { name, folder } => {
                    assert_eq!(name, expected);
                    assert_eq!(
                        folder.trim_end_matches(['\\', '/']),
                        path.trim_end_matches(['\\', '/'])
                    );
                }
                other => panic!("expected Create for {path}, got {other:?}"),
            }
        }
    }

    // ================================================================ Remove Section

    #[test]
    fn last_section_cannot_be_removed() {
        let result = RemoveSectionModal::new("a", sections(&["a"]), 3, 1);
        assert!(matches!(result, Err(RemoveSectionError::LastSection)));
    }

    #[test]
    fn remove_section_targets_exclude_itself() {
        let modal = RemoveSectionModal::new("b", sections(&["a", "b", "c"]), 2, 0).unwrap();
        let ids: Vec<&str> = modal.targets().iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a", "c"]);
        assert_eq!(modal.session_count(), 2);
    }

    #[test]
    fn remove_section_moves_sessions_to_chosen_target() {
        let mut modal = RemoveSectionModal::new("b", sections(&["a", "b", "c"]), 4, 0).unwrap();
        modal.handle(RemoveSectionIntent::MoveSessionsTo("c".into()));
        let out = modal.handle(RemoveSectionIntent::Submit);
        match out {
            RemoveSectionOutcome::Remove {
                section_id,
                move_sessions_to,
                ..
            } => {
                assert_eq!(section_id, "b");
                assert_eq!(move_sessions_to.as_deref(), Some("c"));
            }
            other => panic!("expected Remove, got {other:?}"),
        }
    }

    #[test]
    fn remove_section_close_them() {
        let mut modal = RemoveSectionModal::new("b", sections(&["a", "b"]), 4, 0).unwrap();
        modal.handle(RemoveSectionIntent::CloseSessions);
        match modal.handle(RemoveSectionIntent::Submit) {
            RemoveSectionOutcome::Remove {
                move_sessions_to, ..
            } => assert_eq!(move_sessions_to, None, "Close them closes the panes"),
            other => panic!("expected Remove, got {other:?}"),
        }
    }

    #[test]
    fn remove_section_ignores_invalid_target() {
        let mut modal = RemoveSectionModal::new("b", sections(&["a", "b"]), 1, 0).unwrap();
        modal.handle(RemoveSectionIntent::MoveSessionsTo("b".into())); // itself
        modal.handle(RemoveSectionIntent::MoveSessionsTo("zzz".into())); // unknown
        match modal.handle(RemoveSectionIntent::Submit) {
            RemoveSectionOutcome::Remove {
                move_sessions_to, ..
            } => assert_ne!(move_sessions_to.as_deref(), Some("b")),
            other => panic!("expected Remove, got {other:?}"),
        }
    }

    #[test]
    fn remove_section_saved_command_policy() {
        // Default is the non-destructive Move to All.
        let mut modal = RemoveSectionModal::new("b", sections(&["a", "b"]), 0, 3).unwrap();
        assert!(modal.shows_saved_command_choice());
        assert_eq!(modal.saved_command_count(), 3);
        match modal.handle(RemoveSectionIntent::Submit) {
            RemoveSectionOutcome::Remove { saved_commands, .. } => {
                assert_eq!(saved_commands, SavedCommandPolicy::MoveToAll)
            }
            other => panic!("expected Remove, got {other:?}"),
        }

        let mut modal = RemoveSectionModal::new("b", sections(&["a", "b"]), 0, 3).unwrap();
        modal.handle(RemoveSectionIntent::DeleteSavedCommands);
        match modal.handle(RemoveSectionIntent::Submit) {
            RemoveSectionOutcome::Remove { saved_commands, .. } => {
                assert_eq!(saved_commands, SavedCommandPolicy::DeleteWithSection)
            }
            other => panic!("expected Remove, got {other:?}"),
        }

        let mut modal = RemoveSectionModal::new("b", sections(&["a", "b"]), 0, 3).unwrap();
        modal.handle(RemoveSectionIntent::DeleteSavedCommands);
        modal.handle(RemoveSectionIntent::MoveSavedCommandsToAll);
        match modal.handle(RemoveSectionIntent::Submit) {
            RemoveSectionOutcome::Remove { saved_commands, .. } => {
                assert_eq!(saved_commands, SavedCommandPolicy::MoveToAll)
            }
            other => panic!("expected Remove, got {other:?}"),
        }
    }

    #[test]
    fn remove_section_hides_saved_choice_when_none() {
        let modal = RemoveSectionModal::new("b", sections(&["a", "b"]), 2, 0).unwrap();
        assert!(!modal.shows_saved_command_choice());
    }

    #[test]
    fn remove_section_cancel() {
        let mut modal = RemoveSectionModal::new("b", sections(&["a", "b"]), 2, 1).unwrap();
        assert_eq!(
            modal.handle(RemoveSectionIntent::Key(ModalKey::Escape)),
            RemoveSectionOutcome::Cancel
        );
        let mut modal = RemoveSectionModal::new("b", sections(&["a", "b"]), 2, 1).unwrap();
        assert_eq!(
            modal.handle(RemoveSectionIntent::Cancel),
            RemoveSectionOutcome::Cancel
        );
    }

    // ================================================================ New Agent

    fn agent_modal(overrides: HashMap<String, Vec<String>>) -> NewAgentModal {
        NewAgentModal::new(
            manifests(),
            r"C:\code\atlas",
            overrides,
            ShellQuotingStyle::PowerShell,
        )
    }

    #[test]
    fn new_agent_lists_17_manifests_plus_plain_shell() {
        let modal = agent_modal(HashMap::new());
        let choices = modal.choices();
        assert_eq!(choices.len(), 18);
        let agents: Vec<&str> = choices
            .iter()
            .filter_map(|c| match c {
                AgentChoice::Agent(id) => Some(id.as_str()),
                AgentChoice::PlainShell => None,
            })
            .collect();
        assert_eq!(agents.len(), 17);
        for m in manifests() {
            assert!(agents.contains(&m.id.as_str()), "missing {}", m.id);
        }
        assert_eq!(
            choices
                .iter()
                .filter(|c| **c == AgentChoice::PlainShell)
                .count(),
            1
        );
    }

    #[test]
    fn new_agent_placements_default_and_slot() {
        let modal = agent_modal(HashMap::new());
        assert_eq!(modal.placement(), Placement::NewTab);
        assert_eq!(
            modal.placements(),
            [Placement::NewTab, Placement::SplitRight]
        );

        let modal = agent_modal(HashMap::new()).with_slot(3);
        assert_eq!(modal.placement(), Placement::Slot(3), "slot is preselected");
        assert!(modal.placements().contains(&Placement::Slot(3)));
        assert!(modal.placements().contains(&Placement::NewTab));
        assert!(modal.placements().contains(&Placement::SplitRight));
    }

    #[test]
    fn new_agent_preview_uses_existing_launch_quoting() {
        let mut modal = agent_modal(HashMap::new());
        modal.handle(NewAgentIntent::SelectAgent(AgentChoice::Agent(
            "claude".into(),
        )));
        let claude = manifests().into_iter().find(|m| m.id == "claude").unwrap();
        assert_eq!(
            modal.preview(),
            build_launch_command(&claude, ShellQuotingStyle::PowerShell)
        );
        assert_eq!(modal.preview(), "claude");
    }

    #[test]
    fn new_agent_preview_applies_launch_override_live() {
        let mut overrides = HashMap::new();
        overrides.insert(
            "codex".to_string(),
            vec![
                "codex".to_string(),
                "--profile".to_string(),
                "my work".to_string(),
            ],
        );
        let mut modal = agent_modal(overrides.clone());
        modal.handle(NewAgentIntent::SelectAgent(AgentChoice::Agent(
            "codex".into(),
        )));
        assert_eq!(
            modal.preview(),
            format_command(&overrides["codex"], ShellQuotingStyle::PowerShell)
        );
        assert_eq!(modal.preview(), "codex --profile 'my work'");

        // Switching agent updates the preview live; claude has no override.
        modal.handle(NewAgentIntent::SelectAgent(AgentChoice::Agent(
            "claude".into(),
        )));
        assert_eq!(modal.preview(), "claude");
    }

    #[test]
    fn new_agent_preview_follows_shell_quoting_style() {
        let mut overrides = HashMap::new();
        overrides.insert(
            "claude".to_string(),
            vec![
                "claude".to_string(),
                "--model".to_string(),
                "it's big".to_string(),
            ],
        );
        let mut modal =
            NewAgentModal::new(manifests(), r"C:\code", overrides, ShellQuotingStyle::Posix);
        modal.handle(NewAgentIntent::SelectAgent(AgentChoice::Agent(
            "claude".into(),
        )));
        assert_eq!(modal.preview(), "claude --model 'it'\\''s big'");
    }

    #[test]
    fn new_agent_launch_carries_all_fields() {
        let mut modal = agent_modal(HashMap::new()).with_slot(2);
        modal.handle(NewAgentIntent::SelectAgent(AgentChoice::Agent(
            "claude".into(),
        )));
        modal.handle(NewAgentIntent::SetLabel("  reviewer  ".into()));
        modal.handle(NewAgentIntent::SetCwd(r"D:\repo".into()));
        modal.handle(NewAgentIntent::SetPrompt("fix the build".into()));
        let out = modal.handle(NewAgentIntent::Submit);
        match out {
            NewAgentOutcome::Launch(req) => {
                assert_eq!(req.agent, AgentChoice::Agent("claude".into()));
                assert_eq!(req.label.as_deref(), Some("reviewer"));
                assert_eq!(req.placement, Placement::Slot(2));
                assert_eq!(req.cwd, r"D:\repo");
                assert_eq!(req.initial_prompt.as_deref(), Some("fix the build"));
                assert_eq!(req.command, "claude");
            }
            other => panic!("expected Launch, got {other:?}"),
        }
    }

    #[test]
    fn new_agent_blank_label_and_prompt_are_none() {
        let mut modal = agent_modal(HashMap::new());
        modal.handle(NewAgentIntent::SelectAgent(AgentChoice::Agent(
            "codex".into(),
        )));
        modal.handle(NewAgentIntent::SetLabel("   ".into()));
        modal.handle(NewAgentIntent::SetPrompt("".into()));
        modal.handle(NewAgentIntent::SetPlacement(Placement::SplitRight));
        match modal.handle(NewAgentIntent::Key(ModalKey::Enter)) {
            NewAgentOutcome::Launch(req) => {
                assert_eq!(req.label, None);
                assert_eq!(req.initial_prompt, None);
                assert_eq!(req.placement, Placement::SplitRight);
                assert_eq!(req.cwd, r"C:\code\atlas");
            }
            other => panic!("expected Launch, got {other:?}"),
        }
    }

    #[test]
    fn new_agent_plain_shell_has_no_agent_command() {
        let mut modal = agent_modal(HashMap::new());
        modal.handle(NewAgentIntent::SelectAgent(AgentChoice::PlainShell));
        assert_eq!(modal.preview(), "");
        match modal.handle(NewAgentIntent::Submit) {
            NewAgentOutcome::Launch(req) => {
                assert_eq!(req.agent, AgentChoice::PlainShell);
                assert_eq!(req.command, "");
            }
            other => panic!("expected Launch, got {other:?}"),
        }
    }

    #[test]
    fn new_agent_unknown_agent_is_ignored_and_cancel_works() {
        let mut modal = agent_modal(HashMap::new());
        modal.handle(NewAgentIntent::SelectAgent(AgentChoice::Agent(
            "claude".into(),
        )));
        modal.handle(NewAgentIntent::SelectAgent(AgentChoice::Agent(
            "not-a-real-agent".into(),
        )));
        assert_eq!(modal.selected(), &AgentChoice::Agent("claude".into()));
        assert_eq!(
            modal.handle(NewAgentIntent::Cancel),
            NewAgentOutcome::Cancel
        );
        let mut modal = agent_modal(HashMap::new());
        assert_eq!(
            modal.handle(NewAgentIntent::Key(ModalKey::Escape)),
            NewAgentOutcome::Cancel
        );
    }

    // ================================================================ New Worktree

    #[test]
    fn suggested_branch_uses_kind_and_clock() {
        assert_eq!(
            suggested_branch("claude", clock().now()),
            "agent/claude-20261217-0905"
        );
        let late = NaiveDate::from_ymd_opt(2027, 1, 2)
            .unwrap()
            .and_hms_opt(23, 59, 59)
            .unwrap();
        assert_eq!(suggested_branch("codex", late), "agent/codex-20270102-2359");
    }

    fn repos() -> Vec<String> {
        vec![r"C:\code\atlas".to_string(), r"C:\code\web".to_string()]
    }

    #[test]
    fn new_worktree_suggests_branch_from_launch_agent() {
        let modal = NewWorktreeModal::new(repos(), Some("claude".into()), &clock());
        assert_eq!(modal.branch(), "agent/claude-20261217-0905");
        assert_eq!(modal.repo(), Some(r"C:\code\atlas"));
    }

    #[test]
    fn new_worktree_re_suggests_until_branch_is_edited() {
        let mut modal = NewWorktreeModal::new(repos(), Some("claude".into()), &clock());
        modal.handle(NewWorktreeIntent::SetLaunchAgent(Some("codex".into())));
        assert_eq!(modal.branch(), "agent/codex-20261217-0905");

        modal.handle(NewWorktreeIntent::SetBranch("feature/login".into()));
        modal.handle(NewWorktreeIntent::SetLaunchAgent(Some("claude".into())));
        assert_eq!(modal.branch(), "feature/login", "user edits are kept");
    }

    #[test]
    fn new_worktree_create_outcome() {
        let mut modal = NewWorktreeModal::new(repos(), Some("claude".into()), &clock());
        modal.handle(NewWorktreeIntent::SelectRepo(1));
        modal.handle(NewWorktreeIntent::SetBase("main".into()));
        match modal.handle(NewWorktreeIntent::Submit) {
            NewWorktreeOutcome::Create(req) => {
                assert_eq!(req.repo, r"C:\code\web");
                assert_eq!(req.branch, "agent/claude-20261217-0905");
                assert_eq!(req.base.as_deref(), Some("main"));
                assert_eq!(req.launch_agent.as_deref(), Some("claude"));
            }
            other => panic!("expected Create, got {other:?}"),
        }
    }

    #[test]
    fn new_worktree_blank_branch_or_base() {
        let mut modal = NewWorktreeModal::new(repos(), None, &clock());
        modal.handle(NewWorktreeIntent::SetBranch("   ".into()));
        assert!(!modal.can_create());
        assert_eq!(
            modal.handle(NewWorktreeIntent::Submit),
            NewWorktreeOutcome::None
        );

        modal.handle(NewWorktreeIntent::SetBranch("topic".into()));
        modal.handle(NewWorktreeIntent::SetBase("  ".into()));
        match modal.handle(NewWorktreeIntent::Key(ModalKey::Enter)) {
            NewWorktreeOutcome::Create(req) => {
                assert_eq!(req.branch, "topic");
                assert_eq!(req.base, None, "blank base means current HEAD");
                assert_eq!(req.launch_agent, None);
            }
            other => panic!("expected Create, got {other:?}"),
        }
    }

    #[test]
    fn new_worktree_without_repos_cannot_create() {
        let mut modal = NewWorktreeModal::new(Vec::new(), Some("claude".into()), &clock());
        assert_eq!(modal.repo(), None);
        assert!(!modal.can_create());
        assert_eq!(
            modal.handle(NewWorktreeIntent::Submit),
            NewWorktreeOutcome::None
        );
    }

    fn sample_plan() -> BootstrapPlan {
        let repo = PathBuf::from(r"C:\code\atlas");
        let wt = PathBuf::from(r"C:\wt\atlas\agent-claude-20261217-0905");
        BootstrapPlan {
            repo_root: repo.clone(),
            worktree_root: wt.clone(),
            actions: vec![
                BootstrapAction::Copy {
                    src: repo.join(".env"),
                    dst: wt.join(".env"),
                },
                BootstrapAction::Link {
                    src: repo.join("node_modules"),
                    dst: wt.join("node_modules"),
                },
                BootstrapAction::Skip {
                    path: "missing.txt".into(),
                    reason: SkipReason::SourceMissing,
                },
                BootstrapAction::Setup("cargo fetch".into()),
            ],
        }
    }

    #[test]
    fn new_worktree_bootstrap_preview_is_collapsible() {
        let mut modal = NewWorktreeModal::new(repos(), Some("claude".into()), &clock());
        assert!(!modal.bootstrap_available());
        modal.set_bootstrap_plan(Some(sample_plan()));
        assert!(modal.bootstrap_available());
        assert!(
            modal.bootstrap_enabled(),
            "bootstrap is on when a config exists"
        );
        assert!(!modal.preview_expanded(), "preview starts collapsed");

        modal.handle(NewWorktreeIntent::TogglePreview);
        assert!(modal.preview_expanded());

        let lines = modal.bootstrap_preview();
        let copy = lines
            .iter()
            .find(|l| l.starts_with("copy"))
            .expect("copy line");
        assert!(copy.contains(".env"), "{copy}");
        let link = lines
            .iter()
            .find(|l| l.starts_with("link"))
            .expect("link line");
        assert!(link.contains("node_modules"), "{link}");
        let setup = lines
            .iter()
            .find(|l| l.starts_with("setup"))
            .expect("setup line");
        assert!(setup.contains("cargo fetch"), "{setup}");
        let copy_i = lines.iter().position(|l| l.starts_with("copy")).unwrap();
        let setup_i = lines.iter().position(|l| l.starts_with("setup")).unwrap();
        assert!(copy_i < setup_i, "plan order is kept: {lines:?}");

        modal.handle(NewWorktreeIntent::TogglePreview);
        assert!(!modal.preview_expanded());
    }

    #[test]
    fn new_worktree_bootstrap_checkbox_reaches_outcome() {
        let mut modal = NewWorktreeModal::new(repos(), Some("claude".into()), &clock());
        modal.set_bootstrap_plan(Some(sample_plan()));
        match modal.handle(NewWorktreeIntent::Submit) {
            NewWorktreeOutcome::Create(req) => assert!(req.bootstrap),
            other => panic!("expected Create, got {other:?}"),
        }

        let mut modal = NewWorktreeModal::new(repos(), Some("claude".into()), &clock());
        modal.set_bootstrap_plan(Some(sample_plan()));
        modal.handle(NewWorktreeIntent::ToggleBootstrap);
        assert!(!modal.bootstrap_enabled());
        match modal.handle(NewWorktreeIntent::Submit) {
            NewWorktreeOutcome::Create(req) => assert!(!req.bootstrap),
            other => panic!("expected Create, got {other:?}"),
        }

        // Without a bootstrap config there is nothing to run.
        let mut modal = NewWorktreeModal::new(repos(), Some("claude".into()), &clock());
        modal.handle(NewWorktreeIntent::ToggleBootstrap);
        match modal.handle(NewWorktreeIntent::Submit) {
            NewWorktreeOutcome::Create(req) => assert!(!req.bootstrap),
            other => panic!("expected Create, got {other:?}"),
        }
    }

    #[test]
    fn new_worktree_cancel() {
        let mut modal = NewWorktreeModal::new(repos(), None, &clock());
        assert_eq!(
            modal.handle(NewWorktreeIntent::Key(ModalKey::Escape)),
            NewWorktreeOutcome::Cancel
        );
    }

    // ================================================================ Remove Worktree

    #[test]
    fn clean_worktree_removes_without_force() {
        let mut modal = RemoveWorktreeModal::new(r"C:\wt\atlas\topic", 0);
        assert_eq!(modal.dirty_warning(), None);
        assert!(modal.can_remove());
        assert_eq!(
            modal.handle(RemoveWorktreeIntent::Submit),
            RemoveWorktreeOutcome::Remove {
                path: r"C:\wt\atlas\topic".into(),
                force: false,
            }
        );
    }

    #[test]
    fn dirty_worktree_blocks_removal_without_force() {
        let mut modal = RemoveWorktreeModal::new(r"C:\wt\atlas\topic", 3);
        let warning = modal.dirty_warning().expect("dirty warning");
        assert!(warning.contains('3'), "{warning}");
        assert!(!modal.force());
        assert!(!modal.can_remove());
        assert_eq!(
            modal.handle(RemoveWorktreeIntent::Submit),
            RemoveWorktreeOutcome::None
        );
        assert_eq!(
            modal.handle(RemoveWorktreeIntent::Key(ModalKey::Enter)),
            RemoveWorktreeOutcome::None
        );
    }

    #[test]
    fn force_allows_dirty_removal() {
        let mut modal = RemoveWorktreeModal::new(r"C:\wt\atlas\topic", 1);
        modal.handle(RemoveWorktreeIntent::ToggleForce);
        assert!(modal.force());
        assert!(modal.can_remove());
        assert_eq!(
            modal.handle(RemoveWorktreeIntent::Submit),
            RemoveWorktreeOutcome::Remove {
                path: r"C:\wt\atlas\topic".into(),
                force: true,
            }
        );
        // Unticking Force blocks it again.
        let mut modal = RemoveWorktreeModal::new(r"C:\wt\atlas\topic", 1);
        modal.handle(RemoveWorktreeIntent::ToggleForce);
        modal.handle(RemoveWorktreeIntent::ToggleForce);
        assert!(!modal.can_remove());
    }

    #[test]
    fn remove_worktree_cancel() {
        let mut modal = RemoveWorktreeModal::new(r"C:\wt\atlas\topic", 2);
        assert_eq!(
            modal.handle(RemoveWorktreeIntent::Cancel),
            RemoveWorktreeOutcome::Cancel
        );
        let mut modal = RemoveWorktreeModal::new(r"C:\wt\atlas\topic", 0);
        assert_eq!(
            modal.handle(RemoveWorktreeIntent::Key(ModalKey::Escape)),
            RemoveWorktreeOutcome::Cancel
        );
    }
}
