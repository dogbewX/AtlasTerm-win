//! Acceptance tests for `config` (spec A.1–A.8, criterion 1).
//!
//! Run with `cargo test -p atlasterm-core config::`.

#[path = "support/prefs.rs"]
mod support;

mod config {
    use crate::support::*;
    use atlasterm_core::config::{needs_first_launch_prompt, resolve_default_folder, AppConfig};
    use atlasterm_core::theme::AppearanceMode;
    use serde_json::{json, Map, Value};
    use std::fs;
    use std::path::Path;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().expect("object literal").clone()
    }

    fn backups(dir: &Path) -> Vec<String> {
        let backups = dir.join("config-backups");
        if !backups.is_dir() {
            return Vec::new();
        }
        let mut names: Vec<String> = fs::read_dir(backups)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    // -- defaults ----------------------------------------------------------

    #[test]
    fn defaults_match_spec() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.eula_accepted_version, 0);
        assert_eq!(cfg.default_folder, None);
        assert_eq!(cfg.default_shell_id, None);
        assert_eq!(cfg.appearance, AppearanceMode::System);
        assert_eq!(cfg.terminal_theme, "match");
        assert_eq!(cfg.font_family, "Cascadia Mono, Consolas, monospace");
        assert_eq!(cfg.font_size, 13);
        assert!(!cfg.group_sessions_by_folder);
        assert!(cfg.name_new_sessions);
        assert!(cfg.shell_integration);
        assert!(cfg.log_command_output);
        assert_eq!(cfg.command_output_limit_kb, 32);
        assert_eq!(cfg.session_history_days, 90);
        assert!(cfg.update_automatically_check);
        assert_eq!(cfg.update_skipped_version, None);
        assert_eq!(cfg.update_last_check_unix, None);
        assert!(cfg.offered_integrations.is_empty());
        assert!(cfg.agent_launch_overrides.is_empty());
    }

    #[test]
    fn serializes_snake_case_with_camel_case_mouse_values() {
        let v = serde_json::to_value(AppConfig::default()).unwrap();
        assert_eq!(v["eula_accepted_version"], json!(0));
        assert_eq!(v["terminal_theme"], json!("match"));
        assert_eq!(v["appearance"], json!("system"));
        assert_eq!(v["command_output_limit_kb"], json!(32));
        assert_eq!(v["offered_integrations"], json!([]));
        assert_eq!(
            v["mouse"],
            json!({
                "report_mouse_to_apps": true,
                "copy_on_select": "selectionBuffer",
                "middle_click_paste": "selectionBuffer",
                "right_click": "contextMenu",
                "allow_app_clipboard_write": "ask",
                "warn_on_multiline_paste": true
            })
        );
    }

    // -- load ----------------------------------------------------------------

    #[test]
    fn missing_file_gives_defaults() {
        let dir = temp_dir("cfg-missing");
        let store = config_store(&dir.join("config.json"));
        assert_eq!(store.load(), AppConfig::default());
        assert!(
            !dir.join("config.json").exists(),
            "load must not create the file"
        );
    }

    #[test]
    fn file_with_only_offered_integrations_loads_defaults_plus_list() {
        let dir = temp_dir("cfg-offered");
        let path = dir.join("config.json");
        write(&path, r#"{"offered_integrations":["claude"]}"#);
        let cfg = config_store(&path).load();
        assert_eq!(cfg.offered_integrations, strings(&["claude"]));
        let expected = AppConfig {
            offered_integrations: strings(&["claude"]),
            ..AppConfig::default()
        };
        assert_eq!(cfg, expected);
    }

    #[test]
    fn malformed_json_gives_defaults_and_one_corrupt_backup() {
        let dir = temp_dir("cfg-corrupt");
        let path = dir.join("config.json");
        write(&path, "{ not json");
        let cfg = config_store(&path).load();
        assert_eq!(cfg, AppConfig::default());
        let names = backups(&dir);
        assert_eq!(names.len(), 1, "one backup expected, got {names:?}");
        assert!(names[0].starts_with("config-"), "{names:?}");
        assert!(names[0].ends_with("-corrupt.json"), "{names:?}");
        let backup = fs::read_to_string(dir.join("config-backups").join(&names[0])).unwrap();
        assert_eq!(backup, "{ not json");
    }

    #[test]
    fn non_object_json_is_treated_as_corrupt() {
        let dir = temp_dir("cfg-array");
        let path = dir.join("config.json");
        write(&path, "[1,2,3]");
        assert_eq!(config_store(&path).load(), AppConfig::default());
        assert_eq!(backups(&dir).len(), 1);
    }

    #[test]
    fn corrupt_backups_keep_newest_three() {
        let dir = temp_dir("cfg-rotate");
        let path = dir.join("config.json");
        let store = config_store(&path);
        for i in 0..5 {
            write(&path, &format!("{{ broken {i}"));
            let _ = store.load();
            // UTC stamps may have second resolution; space the backups out.
            std::thread::sleep(std::time::Duration::from_millis(1100));
        }
        let names = backups(&dir);
        assert_eq!(names.len(), 3, "{names:?}");
    }

    #[test]
    fn load_is_normalized() {
        let dir = temp_dir("cfg-load-norm");
        let path = dir.join("config.json");
        write(
            &path,
            r#"{"font_size":40,"command_output_limit_kb":50,"session_history_days":7,"terminal_theme":"  "}"#,
        );
        let cfg = config_store(&path).load();
        assert_eq!(cfg.font_size, 28);
        assert_eq!(cfg.command_output_limit_kb, 32);
        assert_eq!(cfg.session_history_days, 90);
        assert_eq!(cfg.terminal_theme, "match");
    }

    // -- normalization ---------------------------------------------------------

    #[test]
    fn normalization_clamps_and_snaps() {
        let n = |cfg: AppConfig| cfg.normalized();
        assert_eq!(
            n(AppConfig {
                font_size: 40,
                ..Default::default()
            })
            .font_size,
            28
        );
        assert_eq!(
            n(AppConfig {
                font_size: 2,
                ..Default::default()
            })
            .font_size,
            9
        );
        assert_eq!(
            n(AppConfig {
                font_size: 9,
                ..Default::default()
            })
            .font_size,
            9
        );
        assert_eq!(
            n(AppConfig {
                font_size: 28,
                ..Default::default()
            })
            .font_size,
            28
        );
        assert_eq!(
            n(AppConfig {
                command_output_limit_kb: 50,
                ..Default::default()
            })
            .command_output_limit_kb,
            32
        );
        for kb in [8usize, 32, 128] {
            assert_eq!(
                n(AppConfig {
                    command_output_limit_kb: kb,
                    ..Default::default()
                })
                .command_output_limit_kb,
                kb
            );
        }
        assert_eq!(
            n(AppConfig {
                session_history_days: 7,
                ..Default::default()
            })
            .session_history_days,
            90
        );
        for days in [0u32, 30, 90, 365] {
            assert_eq!(
                n(AppConfig {
                    session_history_days: days,
                    ..Default::default()
                })
                .session_history_days,
                days
            );
        }
        assert_eq!(
            n(AppConfig {
                terminal_theme: String::new(),
                ..Default::default()
            })
            .terminal_theme,
            "match"
        );
        assert_eq!(
            n(AppConfig {
                terminal_theme: "   ".into(),
                ..Default::default()
            })
            .terminal_theme,
            "match"
        );
        assert_eq!(
            n(AppConfig {
                terminal_theme: "solarized".into(),
                ..Default::default()
            })
            .terminal_theme,
            "solarized"
        );
        assert_eq!(
            n(AppConfig {
                font_family: String::new(),
                ..Default::default()
            })
            .font_family,
            "Cascadia Mono, Consolas, monospace"
        );
        assert_eq!(
            n(AppConfig {
                default_folder: Some(String::new()),
                ..Default::default()
            })
            .default_folder,
            None
        );
    }

    #[test]
    fn normalization_drops_empty_launch_overrides() {
        let mut cfg = AppConfig::default();
        cfg.agent_launch_overrides
            .insert("claude".into(), Vec::new());
        cfg.agent_launch_overrides
            .insert("codex".into(), strings(&["codex", "--full-auto"]));
        let cfg = cfg.normalized();
        assert!(!cfg.agent_launch_overrides.contains_key("claude"));
        assert_eq!(
            cfg.agent_launch_overrides.get("codex"),
            Some(&strings(&["codex", "--full-auto"]))
        );
    }

    // -- update ----------------------------------------------------------------

    #[test]
    fn update_saves_and_leaves_no_tmp_file() {
        let dir = temp_dir("cfg-tmp");
        let path = dir.join("config.json");
        let store = config_store(&path);
        let saved = store
            .update(|cfg| cfg.font_size = 16)
            .expect("update succeeds");
        assert_eq!(saved.font_size, 16);
        assert!(path.is_file());
        assert!(!dir.join("config.json.tmp").exists());
        assert_eq!(read_json(&path)["font_size"], json!(16));
        assert_eq!(store.load().font_size, 16);
    }

    #[test]
    fn update_normalizes_before_saving() {
        let dir = temp_dir("cfg-update-norm");
        let path = dir.join("config.json");
        let saved = config_store(&path)
            .update(|cfg| cfg.font_size = 99)
            .unwrap();
        assert_eq!(saved.font_size, 28);
        assert_eq!(read_json(&path)["font_size"], json!(28));
    }

    #[test]
    fn unknown_top_level_key_survives_update() {
        let dir = temp_dir("cfg-unknown");
        let path = dir.join("config.json");
        write(&path, r#"{"future_key":{"nested":[1,2]},"font_size":14}"#);
        let store = config_store(&path);
        store.update(|cfg| cfg.name_new_sessions = false).unwrap();
        let v = read_json(&path);
        assert_eq!(v["future_key"], json!({"nested":[1,2]}));
        assert_eq!(v["font_size"], json!(14));
        assert_eq!(v["name_new_sessions"], json!(false));
    }

    #[test]
    fn external_offered_integrations_write_between_load_and_update_is_preserved() {
        let dir = temp_dir("cfg-external");
        let path = dir.join("config.json");
        let store = config_store(&path);
        store.update(|cfg| cfg.font_size = 15).unwrap();
        let _ = store.load();

        // Another writer (#003's mark_offered) edits the file directly.
        let mut v = read_json(&path);
        v["offered_integrations"] = json!(["claude", "codex"]);
        write(&path, &serde_json::to_string_pretty(&v).unwrap());

        let saved = store.update(|cfg| cfg.log_command_output = false).unwrap();
        assert_eq!(saved.offered_integrations, strings(&["claude", "codex"]));
        assert_eq!(saved.font_size, 15);
        let v = read_json(&path);
        assert_eq!(v["offered_integrations"], json!(["claude", "codex"]));
        assert_eq!(v["log_command_output"], json!(false));
    }

    // -- apply_patch -------------------------------------------------------------

    fn seeded(label: &str) -> (std::path::PathBuf, String) {
        let dir = temp_dir(label);
        let path = dir.join("config.json");
        config_store(&path)
            .update(|cfg| {
                cfg.font_size = 15;
                cfg.offered_integrations = strings(&["claude"]);
            })
            .unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        (path, raw)
    }

    #[test]
    fn apply_patch_merges_top_level_keys() {
        let (path, _) = seeded("cfg-patch-ok");
        let store = config_store(&path);
        let saved = store
            .apply_patch(&obj(json!({
                "font_size": 18,
                "appearance": "dark",
                "default_shell_id": "pwsh",
                "group_sessions_by_folder": true
            })))
            .expect("valid patch");
        assert_eq!(saved.font_size, 18);
        assert_eq!(saved.appearance, AppearanceMode::Dark);
        assert_eq!(saved.default_shell_id.as_deref(), Some("pwsh"));
        assert!(saved.group_sessions_by_folder);
        assert_eq!(saved.offered_integrations, strings(&["claude"]));
        assert_eq!(store.load(), saved);
    }

    #[test]
    fn apply_patch_merges_partial_mouse_object() {
        let (path, _) = seeded("cfg-patch-mouse");
        let store = config_store(&path);
        let saved = store
            .apply_patch(&obj(json!({ "mouse": { "right_click": "paste" } })))
            .expect("partial mouse patch");
        let mouse = serde_json::to_value(&saved.mouse).unwrap();
        assert_eq!(mouse["right_click"], json!("paste"));
        assert_eq!(mouse["report_mouse_to_apps"], json!(true));
        assert_eq!(mouse["copy_on_select"], json!("selectionBuffer"));
        assert_eq!(mouse["middle_click_paste"], json!("selectionBuffer"));
        assert_eq!(mouse["allow_app_clipboard_write"], json!("ask"));
        assert_eq!(mouse["warn_on_multiline_paste"], json!(true));

        let saved = store
            .apply_patch(&obj(
                json!({ "mouse": { "allow_app_clipboard_write": "never" } }),
            ))
            .unwrap();
        let mouse = serde_json::to_value(&saved.mouse).unwrap();
        assert_eq!(mouse["allow_app_clipboard_write"], json!("never"));
        assert_eq!(
            mouse["right_click"],
            json!("paste"),
            "earlier mouse key kept"
        );
    }

    fn assert_rejected(label: &str, patch: Value) {
        let (path, before) = seeded(label);
        let result = config_store(&path).apply_patch(&obj(patch.clone()));
        assert!(result.is_err(), "patch {patch} must be rejected");
        let after = fs::read_to_string(&path).unwrap();
        assert_eq!(
            after, before,
            "file must be untouched after rejecting {patch}"
        );
    }

    #[test]
    fn apply_patch_rejects_unknown_key() {
        assert_rejected("cfg-rej-unknown", json!({ "no_such_key": 1 }));
    }

    #[test]
    fn apply_patch_rejects_eula_accepted_version() {
        assert_rejected("cfg-rej-eula", json!({ "eula_accepted_version": 1 }));
    }

    #[test]
    fn apply_patch_rejects_offered_integrations() {
        assert_rejected(
            "cfg-rej-offered",
            json!({ "offered_integrations": ["codex"] }),
        );
    }

    #[test]
    fn apply_patch_rejects_other_rust_owned_keys() {
        assert_rejected(
            "cfg-rej-lastcheck",
            json!({ "update_last_check_unix": 5.0 }),
        );
        assert_rejected(
            "cfg-rej-overrides",
            json!({ "agent_launch_overrides": { "claude": ["claude"] } }),
        );
    }

    #[test]
    fn apply_patch_rejects_wrong_type() {
        assert_rejected("cfg-rej-type", json!({ "font_size": "big" }));
        assert_rejected("cfg-rej-type-bool", json!({ "shell_integration": "yes" }));
        assert_rejected(
            "cfg-rej-mouse-type",
            json!({ "mouse": { "right_click": 3 } }),
        );
    }

    #[test]
    fn apply_patch_rejection_is_atomic_for_mixed_patch() {
        assert_rejected(
            "cfg-rej-mixed",
            json!({ "font_size": 20, "eula_accepted_version": 1 }),
        );
    }

    // -- launch overrides ------------------------------------------------------------

    #[test]
    fn set_launch_override_splits_and_removes() {
        let dir = temp_dir("cfg-override");
        let path = dir.join("config.json");
        let store = config_store(&path);

        let _ = store.set_launch_override("claude", Some(r#"claude --model "opus 5" -c"#));
        let cfg = store.load();
        assert_eq!(
            cfg.agent_launch_overrides.get("claude"),
            Some(&strings(&["claude", "--model", "opus 5", "-c"]))
        );

        let _ = store.set_launch_override("codex", Some("codex"));
        let _ = store.set_launch_override("claude", Some("   "));
        let cfg = store.load();
        assert!(!cfg.agent_launch_overrides.contains_key("claude"));
        assert_eq!(
            cfg.agent_launch_overrides.get("codex"),
            Some(&strings(&["codex"]))
        );

        let _ = store.set_launch_override("codex", None);
        assert!(store.load().agent_launch_overrides.is_empty());
    }

    // -- default folder ----------------------------------------------------------------

    const HOME: &str = r"C:\Users\t";

    #[test]
    fn resolve_default_folder_unset_gives_home() {
        let cfg = AppConfig::default();
        let res = resolve_default_folder(&cfg, Path::new(HOME), &|_| true);
        assert_eq!(res.path, HOME);
        assert!(!res.is_set);
        assert!(!res.is_missing);
    }

    #[test]
    fn resolve_default_folder_existing_gives_folder() {
        let cfg = AppConfig {
            default_folder: Some(r"D:\code".into()),
            ..Default::default()
        };
        let res = resolve_default_folder(&cfg, Path::new(HOME), &|p| p == Path::new(r"D:\code"));
        assert_eq!(res.path, r"D:\code");
        assert!(res.is_set);
        assert!(!res.is_missing);
    }

    #[test]
    fn resolve_default_folder_missing_falls_back_to_home() {
        let cfg = AppConfig {
            default_folder: Some(r"D:\gone".into()),
            ..Default::default()
        };
        let res = resolve_default_folder(&cfg, Path::new(HOME), &|_| false);
        assert_eq!(res.path, HOME);
        assert!(res.is_set);
        assert!(res.is_missing);
    }

    #[test]
    fn needs_first_launch_prompt_truth_table() {
        let unset = resolve_default_folder(&AppConfig::default(), Path::new(HOME), &|_| true);
        let set = resolve_default_folder(
            &AppConfig {
                default_folder: Some(r"D:\code".into()),
                ..Default::default()
            },
            Path::new(HOME),
            &|_| true,
        );
        let missing = resolve_default_folder(
            &AppConfig {
                default_folder: Some(r"D:\gone".into()),
                ..Default::default()
            },
            Path::new(HOME),
            &|_| false,
        );
        assert!(needs_first_launch_prompt(true, &unset));
        assert!(!needs_first_launch_prompt(false, &unset));
        assert!(!needs_first_launch_prompt(true, &set));
        assert!(!needs_first_launch_prompt(false, &set));
        assert!(!needs_first_launch_prompt(true, &missing));
        assert!(!needs_first_launch_prompt(false, &missing));
    }
}
