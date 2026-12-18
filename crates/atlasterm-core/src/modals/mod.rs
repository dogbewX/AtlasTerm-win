//! Pure-Rust view models for every modal the main window shows (spec 10 Â§1).
//!
//! Each modal is a small state machine: the shell forwards keys (`TextKey` + `KeyModifiers`),
//! button clicks and field edits, and gets back an outcome enum (`Accepted`, `Quit`,
//! `Create { .. }`, `Cancel`, ...). Persistence, folder pickers, installers and clocks are
//! injected through the traits below so every flow is tested headlessly. Win32/Direct2D code in
//! `atlasterm-app::modal_layer` only paints these models and forwards input.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use chrono::NaiveDateTime;

use crate::config::{AppConfig, ConfigStore};
use crate::integrations::installer::IntegrationStatus;
use crate::ui_kit::KeyModifiers;

pub mod about;
pub mod default_folder;
pub mod integration_offer;
pub mod license_gate;
pub mod new_agent;
pub mod section;
pub mod terminal_prompts;
pub mod update_prompt;
pub mod worktree;

pub use about::{AboutModal, AboutOutcome};
pub use default_folder::{
    DefaultFolderButton, DefaultFolderModal, DefaultFolderOutcome, DEFAULT_FOLDER_TITLE,
};
pub use integration_offer::{
    IntegrationInstall, IntegrationOfferButton, IntegrationOfferModal, IntegrationOfferOutcome,
    OfferRow, INTEGRATION_OFFER_TITLE,
};
pub use license_gate::{LicenseGate, LicenseGateButton, LicenseGateOutcome};
pub use new_agent::{
    AgentOption, NewAgentButton, NewAgentModal, NewAgentOutcome, NewAgentRequest, Placement,
    PLAIN_SHELL_LABEL,
};
pub use section::{
    can_remove_section, FolderChoice, NewSectionButton, NewSectionModal, NewSectionOutcome,
    RemoveSectionButton, RemoveSectionError, RemoveSectionModal, RemoveSectionOutcome,
    SavedCommandPolicy, SectionRef, SessionDisposition,
};
pub use terminal_prompts::{
    needs_paste_confirmation, osc52_decision, paste_line_count, HeldInput, MultilinePasteButton,
    MultilinePasteOutcome, MultilinePastePrompt, Osc52Button, Osc52Decision, Osc52Outcome,
    Osc52Prompt, PromptQueue, TerminalPrompt,
};
pub use update_prompt::{UpdatePrompt, UpdatePromptButton, UpdatePromptOutcome};
pub use worktree::{
    bootstrap_preview, suggested_branch, BootstrapPreviewLine, NewWorktreeButton, NewWorktreeModal,
    NewWorktreeOutcome, NewWorktreeRequest, RemoveWorktreeButton, RemoveWorktreeModal,
    RemoveWorktreeOutcome,
};

/// Reads and patches `config.json`. Implemented by [`ConfigStore`] and [`MemoryConfig`].
pub trait ConfigSink {
    fn load_config(&self) -> AppConfig;
    /// Applies `f` and persists; returns the saved config.
    fn update_config(&self, f: &mut dyn FnMut(&mut AppConfig)) -> Result<AppConfig, String>;
}

impl ConfigSink for ConfigStore {
    fn load_config(&self) -> AppConfig {
        self.load()
    }

    fn update_config(&self, f: &mut dyn FnMut(&mut AppConfig)) -> Result<AppConfig, String> {
        self.update(|cfg| f(cfg)).map_err(|e| e.to_string())
    }
}

/// In-memory [`ConfigSink`] for tests and previews; counts writes.
#[derive(Debug, Default)]
pub struct MemoryConfig {
    cfg: Mutex<AppConfig>,
    writes: AtomicUsize,
}

impl MemoryConfig {
    pub fn new(cfg: AppConfig) -> Self {
        Self {
            cfg: Mutex::new(cfg),
            writes: AtomicUsize::new(0),
        }
    }

    /// Number of successful `update_config` calls.
    pub fn writes(&self) -> usize {
        self.writes.load(Ordering::SeqCst)
    }
}

impl ConfigSink for MemoryConfig {
    fn load_config(&self) -> AppConfig {
        self.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn update_config(&self, f: &mut dyn FnMut(&mut AppConfig)) -> Result<AppConfig, String> {
        let mut guard = self.cfg.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = guard.clone();
        f(&mut next);
        *guard = next.normalized();
        self.writes.fetch_add(1, Ordering::SeqCst);
        Ok(guard.clone())
    }
}

/// Opens a native folder picker (`atlasterm_win::shell_ui::pick_folder(Some(hwnd), start)`).
/// `None` means the user cancelled.
pub trait FolderPicker {
    fn pick_folder(&self, start: Option<&str>) -> Option<String>;
}

/// Local wall clock, injected so suggested branch names are testable.
pub trait Clock {
    fn now_local(&self) -> NaiveDateTime;
}

/// A clock frozen at one instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedClock(pub NaiveDateTime);

impl Clock for FixedClock {
    fn now_local(&self) -> NaiveDateTime {
        self.0
    }
}

/// The real local clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_local(&self) -> NaiveDateTime {
        chrono::Local::now().naive_local()
    }
}

/// Tab / Shift+Tab focus cycling over a modal's `len` focusable controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusRing {
    len: usize,
    index: usize,
}

impl FocusRing {
    pub fn new(len: usize, initial: usize) -> Self {
        Self {
            len,
            index: if len == 0 { 0 } else { initial.min(len - 1) },
        }
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn set(&mut self, index: usize) {
        if index < self.len {
            self.index = index;
        }
    }

    /// Moves forward, or backward with Shift; wraps so focus never leaves the modal.
    pub fn tab(&mut self, mods: KeyModifiers) {
        if self.len == 0 {
            return;
        }
        self.index = if mods.shift {
            (self.index + self.len - 1) % self.len
        } else {
            (self.index + 1) % self.len
        };
    }
}

/// Which first-run modal is showing after the EULA gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstRunStep {
    DefaultFolder,
    IntegrationOffer(Vec<IntegrationStatus>),
}

/// Orders the first-run modals: the Integration Offer is held until the Default Folder modal
/// resolves.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FirstRunSequence {
    folder_pending: bool,
    offer: Vec<IntegrationStatus>,
}

impl FirstRunSequence {
    /// `needs_folder_prompt` comes from `needs_first_launch_prompt`; `offer` from `pending_offer`.
    pub fn new(needs_folder_prompt: bool, offer: Vec<IntegrationStatus>) -> Self {
        Self {
            folder_pending: needs_folder_prompt,
            offer,
        }
    }

    pub fn current(&self) -> Option<FirstRunStep> {
        if self.folder_pending {
            Some(FirstRunStep::DefaultFolder)
        } else if !self.offer.is_empty() {
            Some(FirstRunStep::IntegrationOffer(self.offer.clone()))
        } else {
            None
        }
    }

    pub fn folder_resolved(&mut self) {
        self.folder_pending = false;
    }

    pub fn offer_resolved(&mut self) {
        self.offer.clear();
    }

    pub fn is_done(&self) -> bool {
        self.current().is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_ring_wraps_both_ways() {
        let mut ring = FocusRing::new(3, 0);
        ring.tab(KeyModifiers::NONE);
        assert_eq!(ring.index(), 1);
        ring.tab(KeyModifiers::SHIFT);
        ring.tab(KeyModifiers::SHIFT);
        assert_eq!(ring.index(), 2);
        ring.tab(KeyModifiers::NONE);
        assert_eq!(ring.index(), 0);
    }

    use crate::agents::bundled_manifests;
    use crate::agents::resume::ShellQuotingStyle;
    use crate::eula::is_eula_accepted;
    use crate::git::bootstrap::{BootstrapAction, BootstrapPlan};
    use crate::integrations::installer::IntegrationMechanism;
    use crate::integrations::offer::pending_offer;
    use crate::ui_kit::{MemoryClipboard, TextKey};
    use crate::update::checker::UpdateInfo;
    use chrono::NaiveDate;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::PathBuf;

    struct Picker(Option<String>);
    impl FolderPicker for Picker {
        fn pick_folder(&self, _start: Option<&str>) -> Option<String> {
            self.0.clone()
        }
    }

    #[derive(Default)]
    struct FakeInstaller(RefCell<Vec<String>>);
    impl IntegrationInstall for FakeInstaller {
        fn install_kind(&self, kind: &str) -> Result<String, String> {
            self.0.borrow_mut().push(kind.to_string());
            Ok(format!("Installed {kind}"))
        }
    }

    fn status(kind: &str) -> IntegrationStatus {
        IntegrationStatus {
            kind: kind.into(),
            mechanism: IntegrationMechanism::Hook,
            installed: false,
            version: None,
            config_path: Some(format!(r"C:\Users\me\.{kind}\settings.json")),
            cli_path: Some(format!(r"C:\bin\{kind}.exe")),
            note: None,
        }
    }

    #[test]
    fn license_gate_agree_quit_and_esc() {
        let cfg = MemoryConfig::default();
        let mut gate = LicenseGate::new();
        assert!(LicenseGate::is_required(false));
        assert!(gate.spawn_allowed().is_err());
        let none = KeyModifiers::NONE;
        assert_eq!(gate.key(TextKey::Escape, none, &cfg), Ok(None));
        assert_eq!(
            gate.click(LicenseGateButton::Quit, &cfg),
            Ok(LicenseGateOutcome::Quit)
        );
        assert_eq!(cfg.writes(), 0);
        assert!(gate.spawn_allowed().is_err());
        assert_eq!(
            gate.key(TextKey::Enter, none, &cfg),
            Ok(Some(LicenseGateOutcome::Accepted))
        );
        assert_eq!(cfg.load_config().eula_accepted_version, 1);
        assert!(gate.spawn_allowed().is_ok());
        assert!(is_eula_accepted(
            cfg.load_config().eula_accepted_version,
            &[],
            None
        ));
        assert_eq!(
            gate.next_phase(true),
            crate::eula::LaunchPhase::DefaultFolder
        );
    }

    #[test]
    fn first_run_folder_then_offer() {
        let cfg = MemoryConfig::default();
        let offer = pending_offer(
            &[status("claude"), status("codex")],
            &cfg.load_config().offered_integrations,
        );
        let mut seq = FirstRunSequence::new(true, offer.clone());
        assert_eq!(seq.current(), Some(FirstRunStep::DefaultFolder));

        let mut folder = DefaultFolderModal::new(r"C:\Users\me");
        assert_eq!(
            folder.click(DefaultFolderButton::Choose, &Picker(None), &cfg),
            Ok(None)
        );
        assert_eq!(cfg.writes(), 0);
        assert_eq!(
            folder.click(
                DefaultFolderButton::Choose,
                &Picker(Some(r"D:\code".into())),
                &cfg
            ),
            Ok(Some(DefaultFolderOutcome::Saved(r"D:\code".into())))
        );
        assert_eq!(
            cfg.load_config().default_folder.as_deref(),
            Some(r"D:\code")
        );
        folder
            .click(DefaultFolderButton::UseHome, &Picker(None), &cfg)
            .unwrap();
        assert_eq!(
            cfg.load_config().default_folder.as_deref(),
            Some(r"C:\Users\me")
        );
        seq.folder_resolved();
        assert_eq!(
            seq.current(),
            Some(FirstRunStep::IntegrationOffer(offer.clone()))
        );

        let mut modal = IntegrationOfferModal::new(&offer);
        assert!(modal
            .rows()
            .iter()
            .all(|r| r.checked && r.config_path.is_some()));
        modal.toggle("codex");
        let installer = FakeInstaller::default();
        let out = modal
            .click(IntegrationOfferButton::Install, &installer, &cfg)
            .unwrap();
        assert!(
            matches!(out, IntegrationOfferOutcome::Installed { ref kinds, .. } if kinds == &["claude".to_string()])
        );
        assert_eq!(
            cfg.load_config().offered_integrations,
            vec!["claude", "codex"]
        );
        assert!(pending_offer(
            &[status("claude"), status("codex")],
            &cfg.load_config().offered_integrations
        )
        .is_empty());
        seq.offer_resolved();
        assert!(seq.is_done());

        let cfg2 = MemoryConfig::default();
        let mut modal = IntegrationOfferModal::new(&offer);
        assert_eq!(
            modal.click(IntegrationOfferButton::NotNow, &installer, &cfg2),
            Ok(IntegrationOfferOutcome::NotNow)
        );
        assert_eq!(
            cfg2.load_config().offered_integrations,
            vec!["claude", "codex"]
        );
    }

    #[test]
    fn section_flows() {
        let mut clip = MemoryClipboard::default();
        let mut m = NewSectionModal::new(r"C:\Users\me");
        assert!(!m.can_create());
        m.set_name("   ");
        assert_eq!(m.key(TextKey::Enter, KeyModifiers::NONE, &mut clip), None);
        m.set_name(" Web ");
        assert_eq!(
            m.key(TextKey::Enter, KeyModifiers::NONE, &mut clip),
            Some(NewSectionOutcome::Create {
                name: "Web".into(),
                folder: None
            })
        );
        assert_eq!(
            m.key(TextKey::Escape, KeyModifiers::NONE, &mut clip),
            Some(NewSectionOutcome::Cancel)
        );
        let drop = NewSectionModal::from_folder_drop(r"C:\Users\me", r"D:\src\atlas");
        assert_eq!(drop.name(), "atlas");
        assert_eq!(
            drop.submit(),
            Some(NewSectionOutcome::Create {
                name: "atlas".into(),
                folder: Some(r"D:\src\atlas".into())
            })
        );

        let sections = [
            SectionRef::new("a", "A"),
            SectionRef::new("b", "B"),
            SectionRef::new("c", "C"),
        ];
        assert_eq!(
            RemoveSectionModal::new("a", &sections[..1], 0, 0),
            Err(RemoveSectionError::LastSection)
        );
        let mut r = RemoveSectionModal::new("a", &sections, 2, 3).unwrap();
        assert_eq!(r.targets().len(), 2);
        assert!(!r.move_sessions_to("a"));
        assert!(r.move_sessions_to("c"));
        r.set_saved_policy(SavedCommandPolicy::DeleteWithSection);
        assert_eq!(
            r.submit(),
            RemoveSectionOutcome::Remove {
                section_id: "a".into(),
                move_tabs_to: Some("c".into()),
                delete_saved_commands: true
            }
        );
        r.close_sessions();
        r.set_saved_policy(SavedCommandPolicy::MoveToAll);
        assert_eq!(
            r.submit(),
            RemoveSectionOutcome::Remove {
                section_id: "a".into(),
                move_tabs_to: None,
                delete_saved_commands: false
            }
        );
    }

    #[test]
    fn new_agent_preview_and_placement() {
        let manifests = bundled_manifests().unwrap();
        let mut overrides = HashMap::new();
        overrides.insert(
            "codex".to_string(),
            vec!["codex".to_string(), "--full-auto".to_string()],
        );
        let mut m = NewAgentModal::new(
            manifests,
            overrides,
            r"C:\work dir",
            ShellQuotingStyle::PowerShell,
            Some(3),
        );
        assert_eq!(m.options().len(), 18);
        assert_eq!(m.options().last().unwrap().display_name, PLAIN_SHELL_LABEL);
        assert_eq!(m.placement(), Placement::Slot(3));
        assert!(m.select_id(Some("claude")));
        m.set_prompt("fix it's bug");
        assert_eq!(m.launch_preview(), "claude 'fix it''s bug'");
        assert!(m.select_id(Some("codex")));
        m.set_prompt("");
        assert_eq!(m.launch_preview(), "codex --full-auto");
        m.select_id(None);
        assert_eq!(m.launch_preview(), "");
        assert!(m.set_placement(Placement::SplitRight));
        match m.submit() {
            Some(NewAgentOutcome::Launch(req)) => {
                assert_eq!(req.agent_id, None);
                assert_eq!(req.placement, Placement::SplitRight);
                assert_eq!(req.cwd, r"C:\work dir");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn worktree_flows() {
        let now = NaiveDate::from_ymd_opt(2026, 12, 16)
            .unwrap()
            .and_hms_opt(9, 18, 0)
            .unwrap();
        let clock = FixedClock(now);
        let mut m = NewWorktreeModal::new(vec![r"C:\repo".into()], "main", &clock);
        assert_eq!(m.branch(), "agent/shell-20261216-0918");
        m.set_launch_agent(Some("claude"));
        assert_eq!(m.branch(), "agent/claude-20261216-0918");
        assert!(!m.bootstrap_available() && !m.bootstrap());
        m.set_bootstrap_plan(Some(BootstrapPlan {
            repo_root: PathBuf::from(r"C:\repo"),
            worktree_root: PathBuf::from(r"C:\wt"),
            actions: vec![
                BootstrapAction::Copy {
                    src: PathBuf::from(r"C:\repo\.env"),
                    dst: PathBuf::from(r"C:\wt\.env"),
                },
                BootstrapAction::Link {
                    src: PathBuf::from(r"C:\repo\node_modules"),
                    dst: PathBuf::from(r"C:\wt\node_modules"),
                },
                BootstrapAction::Setup("npm ci".into()),
            ],
        }));
        assert!(m.bootstrap());
        let verbs: Vec<_> = m
            .plan_preview()
            .iter()
            .map(|l| (l.verb, l.detail.clone()))
            .collect();
        assert_eq!(
            verbs,
            vec![
                ("copy", ".env".to_string()),
                ("link", "node_modules".to_string()),
                ("setup", "npm ci".to_string())
            ]
        );
        m.set_branch("feature/x");
        m.set_launch_agent(Some("codex"));
        assert_eq!(m.branch(), "feature/x");
        assert!(
            matches!(m.submit(), Some(NewWorktreeOutcome::Create(ref r)) if r.branch == "feature/x" && r.base.as_deref() == Some("main") && r.bootstrap)
        );

        let mut r = RemoveWorktreeModal::new(r"C:\wt", Some("feature/x"), 3, false);
        assert_eq!(
            r.dirty_warning().as_deref(),
            Some("3 uncommitted changes will be lost.")
        );
        assert_eq!(r.submit(), None);
        r.set_force(true);
        assert_eq!(
            r.submit(),
            Some(RemoveWorktreeOutcome::Remove {
                path: r"C:\wt".into(),
                force: true
            })
        );
        assert!(!RemoveWorktreeModal::new(r"C:\repo", None, 0, true).can_remove());
    }

    #[test]
    fn terminal_prompts_and_queue() {
        let cfg = MemoryConfig::default();
        assert!(needs_paste_confirmation("a\r\nb\nc\n", true));
        assert!(!needs_paste_confirmation("a\nb", false));
        assert!(!needs_paste_confirmation("one\n", true));
        let mut p = MultilinePastePrompt::new("p1", "a\nb\nc");
        assert_eq!(p.title(), "Paste 3 lines?");
        assert_eq!(
            p.click(MultilinePasteButton::PasteAsOneLine, &cfg),
            Ok(MultilinePasteOutcome::PasteAsOneLine("a b c".into()))
        );
        assert_eq!(cfg.writes(), 0);
        p.set_dont_ask_again(true);
        assert_eq!(
            p.click(MultilinePasteButton::Cancel, &cfg),
            Ok(MultilinePasteOutcome::Cancel)
        );
        assert!(cfg.load_config().mouse.warn_on_multiline_paste);
        assert_eq!(
            p.click(MultilinePasteButton::Paste, &cfg),
            Ok(MultilinePasteOutcome::Paste("a\nb\nc".into()))
        );
        assert!(!cfg.load_config().mouse.warn_on_multiline_paste);

        let o = Osc52Prompt::new("p2", "hi");
        assert_eq!(
            osc52_decision(cfg.load_config().mouse.allow_app_clipboard_write),
            Osc52Decision::Ask
        );
        assert_eq!(
            o.click(Osc52Button::Allow, &cfg),
            Ok(Osc52Outcome::Write("hi".into()))
        );
        o.click(Osc52Button::Always, &cfg).unwrap();
        assert_eq!(
            osc52_decision(cfg.load_config().mouse.allow_app_clipboard_write),
            Osc52Decision::Allow
        );
        assert_eq!(o.click(Osc52Button::Never, &cfg), Ok(Osc52Outcome::Deny));
        assert_eq!(
            osc52_decision(cfg.load_config().mouse.allow_app_clipboard_write),
            Osc52Decision::Deny
        );

        let u = UpdatePrompt::new(UpdateInfo {
            current: "1.0.0".into(),
            version: "1.1.0".into(),
            released: None,
            download_url: "https://example.invalid/x".into(),
        });
        assert_eq!(
            u.click(UpdatePromptButton::Later, &cfg),
            Ok(UpdatePromptOutcome::Later)
        );
        assert_eq!(cfg.load_config().update_skipped_version, None);
        u.click(UpdatePromptButton::SkipThisVersion, &cfg).unwrap();
        assert_eq!(
            cfg.load_config().update_skipped_version.as_deref(),
            Some("1.1.0")
        );

        let mut q = PromptQueue::new();
        q.push(TerminalPrompt::MultilinePaste(MultilinePastePrompt::new(
            "p1", "a\nb",
        )));
        q.push(TerminalPrompt::Osc52(Osc52Prompt::new("p2", "x")));
        q.push(TerminalPrompt::Update(u));
        assert!(q.is_input_held("p1") && !q.is_input_held("p2"));
        assert_eq!(q.route_input("p1", b"ls"), None);
        assert_eq!(q.route_input("p2", b"x"), Some(b"x".to_vec()));
        let (first, released) = q.resolve_current().unwrap();
        assert!(matches!(first, TerminalPrompt::MultilinePaste(_)));
        assert_eq!(released, vec![("p1".to_string(), b"ls".to_vec())]);
        assert!(q.is_input_held("p2"));
        assert!(matches!(
            q.resolve_current().unwrap().0,
            TerminalPrompt::Osc52(_)
        ));
        assert!(matches!(
            q.resolve_current().unwrap().0,
            TerminalPrompt::Update(_)
        ));
        assert!(q.is_empty());
    }

    #[test]
    fn about_lists_native_credits() {
        let about = AboutModal::new();
        let lines = about.acknowledgement_lines();
        assert_eq!(
            lines,
            [
                "windows-rs — MIT/Apache-2.0",
                "vt100 — MIT",
                "rusqlite — MIT"
            ]
        );
        assert_eq!(about.key(TextKey::Escape), Some(AboutOutcome::Close));
    }

    #[test]
    fn memory_config_counts_writes() {
        let cfg = MemoryConfig::default();
        assert_eq!(cfg.writes(), 0);
        cfg.update_config(&mut |c| c.font_size = 99).unwrap();
        assert_eq!(cfg.writes(), 1);
        assert_eq!(cfg.load_config().font_size, crate::config::MAX_FONT_SIZE);
    }
}
