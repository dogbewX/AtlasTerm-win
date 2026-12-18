//! Acceptance tests for the terminal safety prompts: Multiline Paste, OSC 52 write, Update
//! Available, and FIFO queueing with per-pane input hold (spec 10 §1.4, criterion 4).
//!
//! Run with `cargo test -p atlasterm-core --test modals_terminal_prompts`.
//!
//! Contract:
//! - `terminal_prompts::MultilinePastePrompt::new(text)`; `needs_multiline_confirmation(text, &mouse)`.
//! - `terminal_prompts::Osc52Prompt::new()`; `update_prompt::UpdatePrompt::new(version)`.
//! - Every outcome has `apply_to(&mut AppConfig)` for its persisted choice.
//! - `terminal_prompts::PromptQueue` holds `TerminalPrompt`s FIFO, each optionally bound to a pane.

#[path = "support/prefs.rs"]
mod support;

mod modals_terminal_prompts {
    use crate::support::{config_store, temp_dir};
    use atlasterm_core::config::{AppClipboardWrite, AppConfig, MousePreferences};
    use atlasterm_core::modals::terminal_prompts::{
        needs_multiline_confirmation, MultilinePasteIntent, MultilinePasteOutcome,
        MultilinePastePrompt, Osc52Intent, Osc52Outcome, Osc52Prompt, PromptQueue, TerminalPrompt,
    };
    use atlasterm_core::modals::update_prompt::{UpdateIntent, UpdateOutcome, UpdatePrompt};
    use atlasterm_core::modals::ModalKey;

    // ================================================================ Multiline Paste

    #[test]
    fn counts_lines_in_title() {
        let prompt = MultilinePastePrompt::new("echo a\necho b\necho c");
        assert_eq!(prompt.line_count(), 3);
        assert_eq!(prompt.title(), "Paste 3 lines?");

        let crlf = MultilinePastePrompt::new("one\r\ntwo");
        assert_eq!(crlf.line_count(), 2);
        assert_eq!(crlf.title(), "Paste 2 lines?");
    }

    #[test]
    fn confirmation_needed_only_for_multiline_when_enabled() {
        let mouse = MousePreferences::default();
        assert!(mouse.warn_on_multiline_paste);
        assert!(needs_multiline_confirmation("a\nb", &mouse));
        assert!(needs_multiline_confirmation("a\r\nb", &mouse));
        assert!(!needs_multiline_confirmation("single line", &mouse));
        assert!(!needs_multiline_confirmation("", &mouse));

        let off = MousePreferences {
            warn_on_multiline_paste: false,
            ..MousePreferences::default()
        };
        assert!(!needs_multiline_confirmation("a\nb\nc", &off));
    }

    #[test]
    fn paste_keeps_text() {
        let mut prompt = MultilinePastePrompt::new("a\nb\nc");
        match prompt.handle(MultilinePasteIntent::Paste) {
            MultilinePasteOutcome::Paste {
                text,
                dont_ask_again,
            } => {
                assert_eq!(text, "a\nb\nc");
                assert!(!dont_ask_again);
            }
            other => panic!("expected Paste, got {other:?}"),
        }
    }

    #[test]
    fn paste_as_one_line_joins_lines() {
        let mut prompt = MultilinePastePrompt::new("git add .\r\ngit commit\ngit push");
        match prompt.handle(MultilinePasteIntent::PasteAsOneLine) {
            MultilinePasteOutcome::PasteAsOneLine { text, .. } => {
                assert!(!text.contains('\n') && !text.contains('\r'), "{text:?}");
                assert_eq!(text, "git add . git commit git push");
            }
            other => panic!("expected PasteAsOneLine, got {other:?}"),
        }
    }

    #[test]
    fn cancel_and_escape_cancel() {
        let mut prompt = MultilinePastePrompt::new("a\nb");
        assert_eq!(
            prompt.handle(MultilinePasteIntent::Cancel),
            MultilinePasteOutcome::Cancel
        );
        let mut prompt = MultilinePastePrompt::new("a\nb");
        assert_eq!(
            prompt.handle(MultilinePasteIntent::Key(ModalKey::Escape)),
            MultilinePasteOutcome::Cancel
        );
        let mut cfg = AppConfig::default();
        MultilinePasteOutcome::Cancel.apply_to(&mut cfg);
        assert!(cfg.mouse.warn_on_multiline_paste);
    }

    #[test]
    fn dont_ask_again_turns_off_warning() {
        let mut prompt = MultilinePastePrompt::new("a\nb");
        assert!(!prompt.dont_ask_again());
        prompt.handle(MultilinePasteIntent::ToggleDontAskAgain);
        assert!(prompt.dont_ask_again());
        let out = prompt.handle(MultilinePasteIntent::Paste);
        assert!(matches!(
            out,
            MultilinePasteOutcome::Paste {
                dont_ask_again: true,
                ..
            }
        ));

        let dir = temp_dir("modal-paste-dontask");
        let store = config_store(&dir.join("config.json"));
        store.update(|c| out.apply_to(c)).expect("persist");
        let reloaded = config_store(&dir.join("config.json")).load();
        assert!(!reloaded.mouse.warn_on_multiline_paste);
        assert!(!needs_multiline_confirmation("a\nb", &reloaded.mouse));
    }

    #[test]
    fn dont_ask_again_with_one_line_paste_also_persists() {
        let mut prompt = MultilinePastePrompt::new("a\nb");
        prompt.handle(MultilinePasteIntent::ToggleDontAskAgain);
        let out = prompt.handle(MultilinePasteIntent::PasteAsOneLine);
        let mut cfg = AppConfig::default();
        out.apply_to(&mut cfg);
        assert!(!cfg.mouse.warn_on_multiline_paste);
    }

    #[test]
    fn paste_without_dont_ask_keeps_warning() {
        let mut prompt = MultilinePastePrompt::new("a\nb");
        let out = prompt.handle(MultilinePasteIntent::Paste);
        let mut cfg = AppConfig::default();
        out.apply_to(&mut cfg);
        assert!(cfg.mouse.warn_on_multiline_paste);
    }

    // ================================================================ OSC 52

    #[test]
    fn osc52_allow_is_one_shot() {
        let mut prompt = Osc52Prompt::new();
        let out = prompt.handle(Osc52Intent::Allow);
        assert_eq!(out, Osc52Outcome::Allow);
        assert!(out.allows_write());
        let mut cfg = AppConfig::default();
        out.apply_to(&mut cfg);
        assert_eq!(cfg.mouse.allow_app_clipboard_write, AppClipboardWrite::Ask);
    }

    #[test]
    fn osc52_always_persists() {
        let mut prompt = Osc52Prompt::new();
        let out = prompt.handle(Osc52Intent::Always);
        assert_eq!(out, Osc52Outcome::Always);
        assert!(out.allows_write());

        let dir = temp_dir("modal-osc52-always");
        let store = config_store(&dir.join("config.json"));
        store.update(|c| out.apply_to(c)).expect("persist");
        assert_eq!(
            config_store(&dir.join("config.json"))
                .load()
                .mouse
                .allow_app_clipboard_write,
            AppClipboardWrite::Always
        );
    }

    #[test]
    fn osc52_never_persists_and_denies() {
        let mut prompt = Osc52Prompt::new();
        let out = prompt.handle(Osc52Intent::Never);
        assert_eq!(out, Osc52Outcome::Never);
        assert!(!out.allows_write());

        let dir = temp_dir("modal-osc52-never");
        let store = config_store(&dir.join("config.json"));
        store.update(|c| out.apply_to(c)).expect("persist");
        assert_eq!(
            config_store(&dir.join("config.json"))
                .load()
                .mouse
                .allow_app_clipboard_write,
            AppClipboardWrite::Never
        );
    }

    #[test]
    fn osc52_escape_denies_without_persisting() {
        let mut prompt = Osc52Prompt::new();
        let out = prompt.handle(Osc52Intent::Key(ModalKey::Escape));
        assert!(!out.allows_write());
        let mut cfg = AppConfig::default();
        out.apply_to(&mut cfg);
        assert_eq!(cfg.mouse.allow_app_clipboard_write, AppClipboardWrite::Ask);
    }

    // ================================================================ Update Available

    #[test]
    fn update_skip_persists_version() {
        let mut prompt = UpdatePrompt::new("2.1.0");
        assert_eq!(prompt.version(), "2.1.0");
        let out = prompt.handle(UpdateIntent::SkipThisVersion);
        assert_eq!(out, UpdateOutcome::SkipVersion("2.1.0".into()));

        let dir = temp_dir("modal-update-skip");
        let store = config_store(&dir.join("config.json"));
        store.update(|c| out.apply_to(c)).expect("persist");
        assert_eq!(
            config_store(&dir.join("config.json"))
                .load()
                .update_skipped_version
                .as_deref(),
            Some("2.1.0")
        );
    }

    #[test]
    fn update_download_and_later_do_not_persist_skip() {
        let mut prompt = UpdatePrompt::new("2.1.0");
        let download = prompt.handle(UpdateIntent::Download);
        assert_eq!(download, UpdateOutcome::Download);
        let mut prompt = UpdatePrompt::new("2.1.0");
        let later = prompt.handle(UpdateIntent::Later);
        assert_eq!(later, UpdateOutcome::Later);
        let mut prompt = UpdatePrompt::new("2.1.0");
        assert_eq!(
            prompt.handle(UpdateIntent::Key(ModalKey::Escape)),
            UpdateOutcome::Later
        );

        let mut cfg = AppConfig::default();
        download.apply_to(&mut cfg);
        later.apply_to(&mut cfg);
        assert_eq!(cfg.update_skipped_version, None);
    }

    // ================================================================ FIFO queue

    fn paste(text: &str) -> TerminalPrompt {
        TerminalPrompt::MultilinePaste(MultilinePastePrompt::new(text))
    }

    #[test]
    fn queue_is_fifo() {
        let mut queue = PromptQueue::default();
        assert!(queue.is_empty());
        assert!(queue.current().is_none());

        queue.push(Some("pane-1"), paste("a\nb"));
        queue.push(Some("pane-2"), TerminalPrompt::Osc52(Osc52Prompt::new()));
        queue.push(None, TerminalPrompt::Update(UpdatePrompt::new("2.1.0")));
        assert_eq!(queue.len(), 3);

        assert!(matches!(
            queue.current(),
            Some(TerminalPrompt::MultilinePaste(_))
        ));
        assert_eq!(queue.current_pane(), Some("pane-1"));
        assert!(matches!(
            queue.pop(),
            Some(TerminalPrompt::MultilinePaste(_))
        ));

        assert!(matches!(queue.current(), Some(TerminalPrompt::Osc52(_))));
        assert_eq!(queue.current_pane(), Some("pane-2"));
        assert!(matches!(queue.pop(), Some(TerminalPrompt::Osc52(_))));

        assert!(matches!(queue.current(), Some(TerminalPrompt::Update(_))));
        assert_eq!(queue.current_pane(), None);
        assert!(matches!(queue.pop(), Some(TerminalPrompt::Update(_))));

        assert!(queue.pop().is_none());
        assert!(queue.is_empty());
    }

    #[test]
    fn open_prompt_holds_input_for_its_pane() {
        let mut queue = PromptQueue::default();
        assert!(!queue.holds_input_for("pane-1"));

        queue.push(Some("pane-1"), paste("x\ny"));
        queue.push(Some("pane-2"), paste("p\nq"));
        assert!(queue.holds_input_for("pane-1"));
        assert!(
            !queue.holds_input_for("pane-3"),
            "unrelated panes keep typing"
        );

        queue.pop();
        assert!(!queue.holds_input_for("pane-1"), "released once resolved");
        assert!(queue.holds_input_for("pane-2"));

        queue.pop();
        assert!(!queue.holds_input_for("pane-2"));
    }

    #[test]
    fn current_prompt_can_be_driven_in_place() {
        let mut queue = PromptQueue::default();
        queue.push(Some("pane-1"), paste("a\nb"));
        match queue.current_mut() {
            Some(TerminalPrompt::MultilinePaste(p)) => {
                p.handle(MultilinePasteIntent::ToggleDontAskAgain);
            }
            other => panic!("expected paste prompt, got {other:?}"),
        }
        match queue.pop() {
            Some(TerminalPrompt::MultilinePaste(p)) => assert!(p.dont_ask_again()),
            other => panic!("expected paste prompt, got {other:?}"),
        }
    }
}
