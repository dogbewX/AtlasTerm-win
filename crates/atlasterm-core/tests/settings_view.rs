//! Acceptance tests for the Settings window's pure view model (spec 10 §3, job 057 criterion 2).
//!
//! Run with `cargo test -p atlasterm-core --test settings_view`. Headless: no window. Every control
//! change is a `SettingChange` the Settings window applies inside `ConfigStore::update`, then wakes
//! the main window so it applies live.
//!
//! Contract assumed (`crates/atlasterm-core/src/settings_view/mod.rs`,
//! `atlasterm_core::settings_view`):
//!
//! ```ignore
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum SettingsTab { General, Mouse, Notifications, Agents, Shortcuts }
//! impl SettingsTab { pub const ALL: [SettingsTab; 5]; pub fn label(self) -> &'static str; }
//!
//! /// One control change. Variant = the `AppConfig` field in PascalCase.
//! #[derive(Debug, Clone, PartialEq)]
//! pub enum SettingChange {
//!     // General
//!     GroupSessionsByFolder(bool), NameNewSessions(bool), KeepRunningInTray(bool),
//!     DefaultFolder(Option<String>),            // None = Reset to Home
//!     DefaultShellId(Option<String>), Appearance(AppearanceMode), TerminalTheme(String),
//!     FontFamily(String), FontSize(u16),        // clamped to MIN_FONT_SIZE..=MAX_FONT_SIZE
//!     ShellIntegration(bool), LogCommandOutput(bool), CommandOutputLimitKb(usize),
//!     SessionHistoryDays(u32), UpdateAutomaticallyCheck(bool),
//!     // Mouse (`config.json` `mouse.*`)
//!     ReportMouseToApps(bool), CopyOnSelect(ClipboardTarget), MiddleClickPaste(ClipboardTarget),
//!     RightClick(RightClickAction), AllowAppClipboardWrite(AppClipboardWrite),
//!     WarnOnMultilinePaste(bool),
//!     // Notifications
//!     NotifyBlocked(bool), NotifyDone(bool), NotificationStyle(NotificationStyle),
//!     NotifyDelayMs(u64), SoundEnabled(bool), SoundMutedAgent { kind: String, muted: bool },
//!     // Agents
//!     LaunchOverride { kind: String, argv: Vec<String> },   // empty argv clears the override
//! }
//! impl SettingChange {
//!     /// The `config.json` key it writes: the field name, `mouse.<field>` for mouse controls.
//!     pub fn key(&self) -> &'static str;
//!     pub fn tab(&self) -> SettingsTab;
//!     /// True for FontSize / FontFamily: the main window rebuilds DirectWrite cell metrics.
//!     pub fn rebuilds_font_metrics(&self) -> bool;
//! }
//! pub fn apply(cfg: &mut AppConfig, change: SettingChange);
//! pub fn font_size_step(current: u16, delta: i32) -> u16;            // `-` / `+` stepper, clamped
//! pub fn history_choices() -> Vec<(u32, impl ToString)>;             // 30, 90, 365, 0 = "Forever"
//! pub fn appearance_choices() -> Vec<(AppearanceMode, impl ToString)>;
//! pub fn notification_style_choices() -> Vec<(NotificationStyle, impl ToString)>;
//! pub struct ThemeChoice { pub id: String, pub label: String }
//! pub fn theme_choices(custom: &[CustomTheme]) -> Vec<ThemeChoice>;  // built-ins, then custom
//! pub struct ShortcutRow { pub action: impl ToString, pub chord: impl ToString }
//! /// Read-only Shortcuts tab rows; the same table the main window's keymap is built from.
//! pub fn shortcut_rows() -> Vec<ShortcutRow>;
//! ```

#[path = "support/prefs.rs"]
mod support;

mod settings_view {
    use crate::support::{config_store, read_json, temp_dir};
    use atlasterm_core::config::{
        AppClipboardWrite, AppConfig, ClipboardTarget, RightClickAction, MAX_FONT_SIZE,
        MIN_FONT_SIZE, SESSION_HISTORY_CHOICES,
    };
    use atlasterm_core::notify::NotificationStyle;
    use atlasterm_core::settings_view::{
        appearance_choices, apply, font_size_step, history_choices, notification_style_choices,
        shortcut_rows, theme_choices, SettingChange, SettingsTab,
    };
    use atlasterm_core::theme::custom::CustomTheme;
    use atlasterm_core::theme::{AppearanceMode, TerminalTheme};
    use serde_json::{json, Value};
    use std::collections::BTreeSet;

    use SettingChange as C;
    use SettingsTab as T;

    /// Every control: change, config key, owning tab, JSON value expected at the key afterwards.
    /// Each value differs from the `AppConfig::default()` value so the mapping is observable.
    fn controls() -> Vec<(SettingChange, &'static str, SettingsTab, Value)> {
        vec![
            // General
            (
                C::GroupSessionsByFolder(true),
                "group_sessions_by_folder",
                T::General,
                json!(true),
            ),
            (
                C::NameNewSessions(false),
                "name_new_sessions",
                T::General,
                json!(false),
            ),
            (
                C::KeepRunningInTray(true),
                "keep_running_in_tray",
                T::General,
                json!(true),
            ),
            (
                C::DefaultFolder(Some(r"D:\code".into())),
                "default_folder",
                T::General,
                json!(r"D:\code"),
            ),
            (
                C::DefaultShellId(Some("pwsh".into())),
                "default_shell_id",
                T::General,
                json!("pwsh"),
            ),
            (
                C::Appearance(AppearanceMode::Dark),
                "appearance",
                T::General,
                json!("dark"),
            ),
            (
                C::TerminalTheme("atlas-light".into()),
                "terminal_theme",
                T::General,
                json!("atlas-light"),
            ),
            (
                C::FontFamily("Consolas".into()),
                "font_family",
                T::General,
                json!("Consolas"),
            ),
            (C::FontSize(16), "font_size", T::General, json!(16)),
            (
                C::ShellIntegration(false),
                "shell_integration",
                T::General,
                json!(false),
            ),
            (
                C::LogCommandOutput(false),
                "log_command_output",
                T::General,
                json!(false),
            ),
            (
                C::CommandOutputLimitKb(128),
                "command_output_limit_kb",
                T::General,
                json!(128),
            ),
            (
                C::SessionHistoryDays(365),
                "session_history_days",
                T::General,
                json!(365),
            ),
            (
                C::UpdateAutomaticallyCheck(false),
                "update_automatically_check",
                T::General,
                json!(false),
            ),
            // Mouse
            (
                C::ReportMouseToApps(false),
                "mouse.report_mouse_to_apps",
                T::Mouse,
                json!(false),
            ),
            (
                C::CopyOnSelect(ClipboardTarget::Clipboard),
                "mouse.copy_on_select",
                T::Mouse,
                json!("clipboard"),
            ),
            (
                C::MiddleClickPaste(ClipboardTarget::Off),
                "mouse.middle_click_paste",
                T::Mouse,
                json!("off"),
            ),
            (
                C::RightClick(RightClickAction::Paste),
                "mouse.right_click",
                T::Mouse,
                json!("paste"),
            ),
            (
                C::AllowAppClipboardWrite(AppClipboardWrite::Always),
                "mouse.allow_app_clipboard_write",
                T::Mouse,
                json!("always"),
            ),
            (
                C::WarnOnMultilinePaste(false),
                "mouse.warn_on_multiline_paste",
                T::Mouse,
                json!(false),
            ),
            // Notifications
            (
                C::NotifyBlocked(false),
                "notify_blocked",
                T::Notifications,
                json!(false),
            ),
            (
                C::NotifyDone(false),
                "notify_done",
                T::Notifications,
                json!(false),
            ),
            (
                C::NotificationStyle(NotificationStyle::SystemOnly),
                "notification_style",
                T::Notifications,
                json!("system_only"),
            ),
            (
                C::NotifyDelayMs(3_000),
                "notify_delay_ms",
                T::Notifications,
                json!(3_000),
            ),
            (
                C::SoundEnabled(false),
                "sound_enabled",
                T::Notifications,
                json!(false),
            ),
            (
                C::SoundMutedAgent {
                    kind: "claude".into(),
                    muted: true,
                },
                "sound_muted_agents",
                T::Notifications,
                json!(["claude"]),
            ),
            // Agents
            (
                C::LaunchOverride {
                    kind: "codex".into(),
                    argv: vec!["codex".into(), "--full-auto".into()],
                },
                "agent_launch_overrides",
                T::Agents,
                json!({ "codex": ["codex", "--full-auto"] }),
            ),
        ]
    }

    fn value_at(cfg: &AppConfig, key: &str) -> Value {
        let mut v = serde_json::to_value(cfg).expect("serialize config");
        for part in key.split('.') {
            v = v.get(part).cloned().unwrap_or(Value::Null);
        }
        v
    }

    // ------------------------------------------------------------------- tabs

    #[test]
    fn tabs_in_order() {
        let labels: Vec<String> = T::ALL.iter().map(|t| t.label().to_string()).collect();
        assert_eq!(
            labels,
            ["General", "Mouse", "Notifications", "Agents", "Shortcuts"]
        );
    }

    // ---------------------------------------------------------- control mapping

    #[test]
    fn every_control_reports_its_config_key_and_tab() {
        let known = AppConfig::known_keys();
        for (change, key, tab, _) in controls() {
            assert_eq!(change.key(), key, "{change:?}");
            assert_eq!(change.tab(), tab, "{change:?}");
            let top = key.split('.').next().unwrap();
            assert!(
                known.iter().any(|k| k == top),
                "{key} is not an AppConfig key"
            );
        }
    }

    #[test]
    fn every_control_changes_exactly_its_config_key() {
        let base = serde_json::to_value(AppConfig::default()).unwrap();
        for (change, key, _, expected) in controls() {
            let mut cfg = AppConfig::default();
            assert_ne!(
                value_at(&cfg, key),
                expected,
                "{key}: fixture must differ from default"
            );
            apply(&mut cfg, change.clone());
            assert_eq!(value_at(&cfg, key), expected, "{change:?}");

            // Nothing else moved.
            let mut after = serde_json::to_value(&cfg).unwrap();
            let mut before = base.clone();
            let parts: Vec<&str> = key.split('.').collect();
            match parts.as_slice() {
                [top] => {
                    after.as_object_mut().unwrap().remove(*top);
                    before.as_object_mut().unwrap().remove(*top);
                }
                [top, leaf] => {
                    after[*top].as_object_mut().unwrap().remove(*leaf);
                    before[*top].as_object_mut().unwrap().remove(*leaf);
                }
                _ => unreachable!(),
            }
            assert_eq!(after, before, "{change:?} touched other keys");
        }
    }

    #[test]
    fn every_control_change_persists_through_config_store() {
        let dir = temp_dir("settings-view-persist");
        let path = dir.join("config.json");
        let store = config_store(&path);
        for (change, key, _, expected) in controls() {
            store
                .update(|cfg| apply(cfg, change.clone()))
                .expect("save");
            let on_disk = read_json(&path);
            let mut v = on_disk.clone();
            for part in key.split('.') {
                v = v.get(part).cloned().unwrap_or(Value::Null);
            }
            assert_eq!(v, expected, "{key} on disk");
            assert_eq!(value_at(&store.load(), key), expected, "{key} reloaded");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn default_folder_reset_to_home_clears_the_key() {
        let mut cfg = AppConfig {
            default_folder: Some(r"C:\work".into()),
            ..AppConfig::default()
        };
        apply(&mut cfg, C::DefaultFolder(None));
        assert_eq!(cfg.default_folder, None);
    }

    #[test]
    fn per_agent_mute_toggles_without_duplicates() {
        let mut cfg = AppConfig::default();
        let mute = |kind: &str, muted| C::SoundMutedAgent {
            kind: kind.into(),
            muted,
        };
        apply(&mut cfg, mute("claude", true));
        apply(&mut cfg, mute("claude", true));
        apply(&mut cfg, mute("codex", true));
        let set: BTreeSet<String> = cfg.sound_muted_agents.iter().cloned().collect();
        assert_eq!(
            cfg.sound_muted_agents.len(),
            2,
            "{:?}",
            cfg.sound_muted_agents
        );
        assert!(set.contains("claude") && set.contains("codex"));
        apply(&mut cfg, mute("claude", false));
        assert_eq!(cfg.sound_muted_agents, vec!["codex".to_string()]);
        apply(&mut cfg, mute("gemini", false));
        assert_eq!(cfg.sound_muted_agents, vec!["codex".to_string()]);
    }

    #[test]
    fn empty_launch_override_clears_it() {
        let mut cfg = AppConfig::default();
        apply(
            &mut cfg,
            C::LaunchOverride {
                kind: "claude".into(),
                argv: vec!["claude".into(), "--model".into(), "opus".into()],
            },
        );
        assert_eq!(
            cfg.agent_launch_overrides.get("claude"),
            Some(&vec![
                "claude".to_string(),
                "--model".to_string(),
                "opus".to_string()
            ])
        );
        apply(
            &mut cfg,
            C::LaunchOverride {
                kind: "claude".into(),
                argv: vec![],
            },
        );
        assert!(!cfg.agent_launch_overrides.contains_key("claude"));
    }

    #[test]
    fn only_font_controls_rebuild_cell_metrics() {
        for (change, _, _, _) in controls() {
            let expected = matches!(change, C::FontSize(_) | C::FontFamily(_));
            assert_eq!(change.rebuilds_font_metrics(), expected, "{change:?}");
        }
    }

    #[test]
    fn notification_style_choices_map_labels_to_config_values() {
        let choices: Vec<(NotificationStyle, String)> = notification_style_choices()
            .into_iter()
            .map(|(v, l)| (v, l.to_string()))
            .collect();
        assert_eq!(
            choices,
            vec![
                (NotificationStyle::Auto, "Auto".to_string()),
                (NotificationStyle::ToastOnly, "In-app Toast".to_string()),
                (NotificationStyle::SystemOnly, "Windows Toast".to_string()),
                (NotificationStyle::Both, "Both".to_string()),
                (NotificationStyle::Off, "Off".to_string()),
            ]
        );
    }

    #[test]
    fn appearance_choices_are_system_light_dark() {
        let choices: Vec<(AppearanceMode, String)> = appearance_choices()
            .into_iter()
            .map(|(v, l)| (v, l.to_string()))
            .collect();
        assert_eq!(
            choices,
            vec![
                (AppearanceMode::System, "System".to_string()),
                (AppearanceMode::Light, "Light".to_string()),
                (AppearanceMode::Dark, "Dark".to_string()),
            ]
        );
    }

    // -------------------------------------------------------------- font size

    #[test]
    fn font_size_change_is_clamped() {
        let mut cfg = AppConfig::default();
        apply(&mut cfg, C::FontSize(MAX_FONT_SIZE + 20));
        assert_eq!(cfg.font_size, MAX_FONT_SIZE);
        apply(&mut cfg, C::FontSize(1));
        assert_eq!(cfg.font_size, MIN_FONT_SIZE);
        apply(&mut cfg, C::FontSize(MIN_FONT_SIZE));
        assert_eq!(cfg.font_size, MIN_FONT_SIZE);
        apply(&mut cfg, C::FontSize(MAX_FONT_SIZE));
        assert_eq!(cfg.font_size, MAX_FONT_SIZE);
    }

    #[test]
    fn font_size_stepper_moves_one_point_and_stops_at_the_bounds() {
        assert_eq!(font_size_step(13, 1), 14);
        assert_eq!(font_size_step(13, -1), 12);
        assert_eq!(font_size_step(MAX_FONT_SIZE, 1), MAX_FONT_SIZE);
        assert_eq!(font_size_step(MIN_FONT_SIZE, -1), MIN_FONT_SIZE);
        assert_eq!(font_size_step(MIN_FONT_SIZE, -100), MIN_FONT_SIZE);
        assert_eq!(font_size_step(MAX_FONT_SIZE, 100), MAX_FONT_SIZE);
        assert_eq!(
            font_size_step(2, 0),
            MIN_FONT_SIZE,
            "out-of-range input is clamped"
        );
    }

    // -------------------------------------------------------------- retention

    #[test]
    fn retention_choices_are_30_90_365_and_forever() {
        let choices: Vec<(u32, String)> = history_choices()
            .into_iter()
            .map(|(d, l)| (d, l.to_string()))
            .collect();
        let days: Vec<u32> = choices.iter().map(|(d, _)| *d).collect();
        assert_eq!(days, vec![30, 90, 365, 0]);
        for (d, label) in &choices[..3] {
            assert!(label.contains(&d.to_string()), "{label}");
        }
        assert_eq!(choices[3].1, "Forever");
        for d in &days {
            assert!(SESSION_HISTORY_CHOICES.contains(d));
        }
    }

    #[test]
    fn retention_forever_persists_as_zero_and_unsupported_values_snap_back() {
        let dir = temp_dir("settings-view-retention");
        let store = config_store(&dir.join("config.json"));
        let saved = store
            .update(|cfg| apply(cfg, C::SessionHistoryDays(0)))
            .unwrap();
        assert_eq!(saved.session_history_days, 0);
        let saved = store
            .update(|cfg| apply(cfg, C::SessionHistoryDays(7)))
            .unwrap();
        assert!(
            SESSION_HISTORY_CHOICES.contains(&saved.session_history_days),
            "{}",
            saved.session_history_days
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    // ------------------------------------------------------------------ themes

    fn custom(id: &str) -> CustomTheme {
        let mut theme = TerminalTheme::atlas_dark();
        theme.name = format!("{id} theme");
        CustomTheme {
            id: id.to_string(),
            theme,
        }
    }

    #[test]
    fn theme_list_starts_with_built_ins() {
        let list = theme_choices(&[]);
        let pairs: Vec<(String, String)> = list
            .iter()
            .map(|c| (c.id.clone(), c.label.clone()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("match".to_string(), "Match appearance".to_string()),
                ("atlas-dark".to_string(), "Atlas Dark".to_string()),
                ("atlas-light".to_string(), "Atlas Light".to_string()),
            ]
        );
    }

    #[test]
    fn theme_list_appends_custom_themes_in_order_and_skips_reserved_ids() {
        let list = theme_choices(&[custom("solarized"), custom("atlas-dark"), custom("nord")]);
        let ids: Vec<String> = list.iter().map(|c| c.id.clone()).collect();
        assert_eq!(
            ids,
            ["match", "atlas-dark", "atlas-light", "solarized", "nord"]
        );
        for c in &list {
            assert!(!c.label.trim().is_empty(), "{}", c.id);
        }
    }

    #[test]
    fn choosing_a_custom_theme_writes_its_id() {
        let list = theme_choices(&[custom("nord")]);
        let nord = list.iter().find(|c| c.id == "nord").unwrap();
        let mut cfg = AppConfig::default();
        apply(&mut cfg, C::TerminalTheme(nord.id.clone()));
        assert_eq!(cfg.terminal_theme, "nord");
    }

    // --------------------------------------------------------------- shortcuts

    /// Every chord in `docs/ARCHITECTURE.md` §4.5 and the `atlasterm-app` keymap table, spelled
    /// the way `crates/atlasterm-app/tests/keymap.rs` names them.
    const KEYMAP_CHORDS: &[&str] = &[
        "Ctrl+Shift+T",
        "Ctrl+Shift+W",
        "Ctrl+Alt+W",
        "Alt+Left",
        "Alt+Up",
        "Alt+Right",
        "Alt+Down",
        "Ctrl+Tab",
        "Ctrl+Shift+Tab",
        "Ctrl+Alt+Down",
        "Ctrl+Alt+Up",
        "Ctrl+Alt+2",
        "Ctrl+Alt+Shift+2",
        "Ctrl+Alt+3",
        "Ctrl+Alt+4",
        "Ctrl+Shift+Enter",
        "Ctrl+Shift+R",
        "Ctrl+Alt+B",
        "Ctrl+Alt+S",
        "Ctrl+Alt+I",
        "Ctrl+Alt+C",
        "Ctrl+Shift+S",
        "Ctrl+Shift+N",
        "Ctrl+Shift+O",
        "Ctrl+Alt+N",
        "Ctrl+Alt+G",
        "Ctrl+Alt+H",
        "Ctrl+,",
        "Ctrl+Shift+C",
        "Ctrl+Shift+V",
        "Alt+Shift+V",
        "Ctrl+Shift+.",
    ];

    fn chords() -> Vec<String> {
        shortcut_rows()
            .iter()
            .map(|r| r.chord.to_string())
            .collect()
    }

    #[test]
    fn shortcuts_table_lists_every_keymap_chord() {
        let set: BTreeSet<String> = chords().into_iter().collect();
        for chord in KEYMAP_CHORDS {
            assert!(
                set.contains(*chord),
                "Shortcuts tab is missing {chord}: {set:?}"
            );
        }
        let tab_select = set.contains("Alt+1…9")
            || set.contains("Alt+1...9")
            || (1..=9).all(|n| set.contains(&format!("Alt+{n}")));
        assert!(tab_select, "Shortcuts tab is missing Alt+1…9: {set:?}");
    }

    #[test]
    fn shortcuts_table_has_unique_chords_and_terse_actions() {
        let rows = shortcut_rows();
        let all = chords();
        let unique: BTreeSet<&String> = all.iter().collect();
        assert_eq!(unique.len(), all.len(), "duplicate chords: {all:?}");
        for row in &rows {
            let action = row.action.to_string();
            assert!(!action.trim().is_empty(), "{}", row.chord.to_string());
            assert!(
                !action.chars().any(|c| c as u32 >= 0x1F000),
                "no emoji: {action}"
            );
        }
    }

    #[test]
    fn shortcuts_table_never_claims_terminal_ctrl_chords() {
        for chord in chords() {
            if let Some(rest) = chord.strip_prefix("Ctrl+") {
                let single = !rest.contains('+') && rest.len() == 1;
                assert!(
                    !(single && rest.chars().all(|c| c.is_ascii_alphabetic())),
                    "{chord} would hijack a terminal Ctrl chord"
                );
            }
        }
    }

    #[test]
    fn shortcuts_table_names_the_main_actions() {
        let rows = shortcut_rows();
        let all = chords();
        let action_for = |chord: &str| {
            rows.iter()
                .zip(all.iter())
                .find(|(_, c)| c.as_str() == chord)
                .map(|(r, _)| r.action.to_string().to_lowercase())
                .unwrap_or_default()
        };
        assert!(action_for("Ctrl+Alt+H").contains("sessions"));
        assert!(action_for("Ctrl+,").contains("settings"));
        assert!(action_for("Ctrl+Alt+N").contains("agent"));
        assert!(action_for("Ctrl+Alt+G").contains("worktree"));
        assert!(action_for("Ctrl+Shift+N").contains("section"));
    }
}
