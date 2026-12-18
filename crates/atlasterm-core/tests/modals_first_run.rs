//! Acceptance tests for the first-run DefaultFolder and IntegrationOffer modals
//! (spec 10 §1.2–1.3, criterion 2).
//!
//! Run with `cargo test -p atlasterm-core --test modals_first_run`.
//!
//! Contract:
//! - `modals::FirstRunSequence::new(eula_ok, needs_folder_prompt, has_pending_offer)` orders the
//!   gates; `current()` is the open one; `complete(step)` resolves it. The offer is held until the
//!   folder modal resolves.
//! - `DefaultFolderModal::new(home)`: `Choose` returns `RequestPick` (the shell calls
//!   `shell_ui::pick_folder`), `Picked(Some(path))` / `UseHome` return `Set(path)`;
//!   `Set.apply_to(&mut AppConfig)` writes `default_folder`.
//! - `IntegrationOfferModal::new(pending_offer(..))`: rows pre-checked; `Install` / `NotNow`
//!   outcomes both carry every listed kind in `offered()`, and `apply_to` merges them into
//!   `offered_integrations`.

#[path = "support/prefs.rs"]
mod support;

mod modals_first_run {
    use crate::support::{config_store, temp_dir};
    use atlasterm_core::config::{needs_first_launch_prompt, resolve_default_folder, AppConfig};
    use atlasterm_core::integrations::installer::{IntegrationMechanism, IntegrationStatus};
    use atlasterm_core::integrations::offer::pending_offer;
    use atlasterm_core::modals::default_folder::{
        DefaultFolderIntent, DefaultFolderModal, DefaultFolderOutcome,
    };
    use atlasterm_core::modals::integration_offer::{
        IntegrationOfferIntent, IntegrationOfferModal, IntegrationOfferOutcome,
    };
    use atlasterm_core::modals::{FirstRunSequence, FirstRunStep, ModalKey};
    use std::path::Path;

    const HOME: &str = r"C:\Users\dev";

    fn status(kind: &str, cli: bool, installed: bool) -> IntegrationStatus {
        IntegrationStatus {
            kind: kind.to_string(),
            mechanism: IntegrationMechanism::Hook,
            installed,
            version: installed.then_some(1),
            config_path: Some(format!(r"C:\Users\dev\.{kind}\settings.json")),
            cli_path: cli.then(|| format!(r"C:\tools\{kind}.exe")),
            note: None,
        }
    }

    fn all_statuses() -> Vec<IntegrationStatus> {
        vec![
            status("claude", true, false),
            status("codex", true, false),
            status("antigravity", true, false),
            status("copilot", true, false),
        ]
    }

    // ---------------------------------------------------------------- sequencing

    #[test]
    fn sequence_runs_eula_then_folder_then_offer() {
        let mut seq = FirstRunSequence::new(false, true, true);
        assert_eq!(seq.current(), Some(FirstRunStep::LicenseGate));
        seq.complete(FirstRunStep::LicenseGate);
        assert_eq!(seq.current(), Some(FirstRunStep::DefaultFolder));
        seq.complete(FirstRunStep::DefaultFolder);
        assert_eq!(seq.current(), Some(FirstRunStep::IntegrationOffer));
        seq.complete(FirstRunStep::IntegrationOffer);
        assert_eq!(seq.current(), None);
    }

    #[test]
    fn offer_is_held_until_default_folder_resolves() {
        let mut seq = FirstRunSequence::new(true, true, true);
        assert_eq!(seq.current(), Some(FirstRunStep::DefaultFolder));
        // Completing the offer out of order must not skip the folder modal.
        seq.complete(FirstRunStep::IntegrationOffer);
        assert_eq!(seq.current(), Some(FirstRunStep::DefaultFolder));
        seq.complete(FirstRunStep::DefaultFolder);
        assert_eq!(seq.current(), Some(FirstRunStep::IntegrationOffer));
    }

    #[test]
    fn sequence_skips_gates_that_do_not_apply() {
        let mut seq = FirstRunSequence::new(true, false, true);
        assert_eq!(seq.current(), Some(FirstRunStep::IntegrationOffer));
        seq.complete(FirstRunStep::IntegrationOffer);
        assert_eq!(seq.current(), None);

        assert_eq!(FirstRunSequence::new(true, false, false).current(), None);
        let mut eula_only = FirstRunSequence::new(false, false, false);
        assert_eq!(eula_only.current(), Some(FirstRunStep::LicenseGate));
        eula_only.complete(FirstRunStep::LicenseGate);
        assert_eq!(eula_only.current(), None);
    }

    #[test]
    fn folder_prompt_only_on_fresh_install_without_default_folder() {
        let cfg = AppConfig::default();
        let res = resolve_default_folder(&cfg, Path::new(HOME), &|_| true);
        assert!(needs_first_launch_prompt(true, &res));
        let seq = FirstRunSequence::new(true, needs_first_launch_prompt(true, &res), false);
        assert_eq!(seq.current(), Some(FirstRunStep::DefaultFolder));

        let set = AppConfig {
            default_folder: Some(r"D:\code".into()),
            ..AppConfig::default()
        };
        let res = resolve_default_folder(&set, Path::new(HOME), &|_| true);
        assert!(!needs_first_launch_prompt(true, &res));
    }

    // ---------------------------------------------------------------- default folder

    #[test]
    fn default_folder_title() {
        let modal = DefaultFolderModal::new(HOME);
        assert_eq!(modal.title(), "Choose the folder AtlasTerm starts in");
    }

    #[test]
    fn choose_requests_a_picker_then_persists_pick() {
        let mut modal = DefaultFolderModal::new(HOME);
        assert_eq!(
            modal.handle(DefaultFolderIntent::Choose),
            DefaultFolderOutcome::RequestPick
        );
        let out = modal.handle(DefaultFolderIntent::Picked(Some(r"D:\work\repos".into())));
        assert_eq!(out, DefaultFolderOutcome::Set(r"D:\work\repos".into()));

        let mut cfg = AppConfig::default();
        out.apply_to(&mut cfg);
        assert_eq!(cfg.default_folder.as_deref(), Some(r"D:\work\repos"));
    }

    #[test]
    fn cancelled_picker_keeps_modal_open() {
        let mut modal = DefaultFolderModal::new(HOME);
        modal.handle(DefaultFolderIntent::Choose);
        let out = modal.handle(DefaultFolderIntent::Picked(None));
        assert_eq!(out, DefaultFolderOutcome::None);
        let mut cfg = AppConfig::default();
        out.apply_to(&mut cfg);
        assert_eq!(cfg.default_folder, None);
    }

    #[test]
    fn use_home_persists_userprofile() {
        let mut modal = DefaultFolderModal::new(HOME);
        let out = modal.handle(DefaultFolderIntent::UseHome);
        assert_eq!(out, DefaultFolderOutcome::Set(HOME.into()));

        let dir = temp_dir("modal-default-folder");
        let store = config_store(&dir.join("config.json"));
        store.update(|c| out.apply_to(c)).expect("persist folder");
        let reloaded = config_store(&dir.join("config.json")).load();
        assert_eq!(reloaded.default_folder.as_deref(), Some(HOME));
        let res = resolve_default_folder(&reloaded, Path::new(HOME), &|_| true);
        assert!(res.is_set);
        assert!(!needs_first_launch_prompt(true, &res), "no second prompt");
    }

    #[test]
    fn default_folder_esc_does_not_resolve() {
        let mut modal = DefaultFolderModal::new(HOME);
        let out = modal.handle(DefaultFolderIntent::Key(ModalKey::Escape));
        assert_eq!(out, DefaultFolderOutcome::None);
    }

    // ---------------------------------------------------------------- integration offer

    #[test]
    fn offer_title_and_pre_checked_rows_with_paths() {
        let pending = pending_offer(&all_statuses(), &[]);
        let modal = IntegrationOfferModal::new(pending);
        assert_eq!(modal.title(), "Resume agent sessions later");
        let rows = modal.rows();
        let kinds: Vec<&str> = rows.iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(kinds, ["claude", "codex", "antigravity", "copilot"]);
        for row in rows {
            assert!(row.checked, "{} is pre-checked", row.kind);
            assert_eq!(
                row.config_path.as_deref(),
                Some(format!(r"C:\Users\dev\.{}\settings.json", row.kind).as_str())
            );
        }
    }

    #[test]
    fn offer_lists_only_pending_kinds() {
        let statuses = vec![
            status("claude", true, false),
            status("codex", false, false),     // CLI not found
            status("antigravity", true, true), // already installed
            status("copilot", true, false),
        ];
        let modal = IntegrationOfferModal::new(pending_offer(&statuses, &[]));
        let kinds: Vec<&str> = modal.rows().iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(kinds, ["claude", "copilot"]);
    }

    #[test]
    fn install_runs_checked_kinds_and_persists_all_offered() {
        let mut modal = IntegrationOfferModal::new(pending_offer(&all_statuses(), &[]));
        modal.handle(IntegrationOfferIntent::Toggle(1)); // uncheck codex
        assert!(!modal.rows()[1].checked);
        let out = modal.handle(IntegrationOfferIntent::Install);
        match &out {
            IntegrationOfferOutcome::Install { kinds, .. } => {
                assert_eq!(kinds, &["claude", "antigravity", "copilot"]);
            }
            other => panic!("expected Install, got {other:?}"),
        }
        assert_eq!(out.offered(), ["claude", "codex", "antigravity", "copilot"]);

        let mut cfg = AppConfig::default();
        out.apply_to(&mut cfg);
        assert_eq!(
            cfg.offered_integrations,
            ["claude", "codex", "antigravity", "copilot"]
        );
    }

    #[test]
    fn not_now_persists_offered_without_installing() {
        let mut modal = IntegrationOfferModal::new(pending_offer(&all_statuses(), &[]));
        let out = modal.handle(IntegrationOfferIntent::NotNow);
        assert!(
            matches!(out, IntegrationOfferOutcome::NotNow { .. }),
            "{out:?}"
        );
        assert_eq!(out.offered(), ["claude", "codex", "antigravity", "copilot"]);

        let dir = temp_dir("modal-offer-notnow");
        let store = config_store(&dir.join("config.json"));
        store.update(|c| out.apply_to(c)).expect("persist offered");
        let reloaded = config_store(&dir.join("config.json")).load();
        assert_eq!(
            reloaded.offered_integrations,
            ["claude", "codex", "antigravity", "copilot"]
        );
    }

    #[test]
    fn toggle_twice_rechecks() {
        let mut modal = IntegrationOfferModal::new(pending_offer(&all_statuses(), &[]));
        modal.handle(IntegrationOfferIntent::Toggle(0));
        modal.handle(IntegrationOfferIntent::Toggle(0));
        assert!(modal.rows()[0].checked);
        modal.handle(IntegrationOfferIntent::Toggle(99)); // out of range is ignored
        assert_eq!(modal.rows().len(), 4);
    }

    #[test]
    fn apply_merges_with_existing_offered_without_duplicates() {
        let mut cfg = AppConfig {
            offered_integrations: vec!["claude".into()],
            ..AppConfig::default()
        };
        let statuses = all_statuses();
        let modal_pending = pending_offer(&statuses, &cfg.offered_integrations);
        let mut modal = IntegrationOfferModal::new(modal_pending);
        assert_eq!(modal.rows().len(), 3, "claude was offered before");
        modal
            .handle(IntegrationOfferIntent::NotNow)
            .apply_to(&mut cfg);
        assert_eq!(
            cfg.offered_integrations,
            ["claude", "codex", "antigravity", "copilot"]
        );
    }

    #[test]
    fn neither_choice_re_prompts() {
        for intent in [
            IntegrationOfferIntent::Install,
            IntegrationOfferIntent::NotNow,
        ] {
            let statuses = all_statuses();
            let mut cfg = AppConfig::default();
            let label = format!("{intent:?}");
            let mut modal = IntegrationOfferModal::new(pending_offer(&statuses, &[]));
            modal.handle(intent).apply_to(&mut cfg);
            assert!(
                pending_offer(&statuses, &cfg.offered_integrations).is_empty(),
                "no re-offer after {label}"
            );
            let seq = FirstRunSequence::new(
                true,
                false,
                !pending_offer(&statuses, &cfg.offered_integrations).is_empty(),
            );
            assert_eq!(seq.current(), None);
        }
    }

    #[test]
    fn offer_esc_counts_as_not_now() {
        let mut modal = IntegrationOfferModal::new(pending_offer(&all_statuses(), &[]));
        let out = modal.handle(IntegrationOfferIntent::Key(ModalKey::Escape));
        assert!(
            matches!(out, IntegrationOfferOutcome::NotNow { .. }),
            "{out:?}"
        );
        assert_eq!(out.offered().len(), 4);
    }
}
