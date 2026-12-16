//! Acceptance tests for `integrations::installer` (spec A.5–A.6, criterion 1).

#[path = "support/integrations.rs"]
mod support;

mod integrations {
    mod installer {
        use crate::support::*;
        use atlasterm_core::integrations::IntegrationError;
        use serde_json::json;
        use std::path::PathBuf;

        // ---- idempotency ------------------------------------------------------

        #[test]
        fn second_install_leaves_every_target_file_unchanged() {
            let fs = mem();
            let inst = installer(&fs);
            let paths = [CLAUDE_PATH, CODEX_PATH, ANTIGRAVITY_PATH, COPILOT_PATH];
            for (kind, path) in HOOK_KINDS.iter().zip(paths) {
                inst.install(kind).unwrap();
                let first = get(&fs, path);
                inst.install(kind).unwrap();
                assert_eq!(get(&fs, path), first, "{kind}: second install changed the file");
                assert_eq!(count_marked(&get_json(&fs, path), kind), 1);
            }
        }

        #[test]
        fn second_install_into_fixture_keeps_exactly_one_marked_entry() {
            let fs = mem();
            put(&fs, CLAUDE_PATH, &fixture("claude-settings.json"));
            let inst = installer(&fs);
            inst.install("claude").unwrap();
            let first = get(&fs, CLAUDE_PATH);
            inst.install("claude").unwrap();
            assert_eq!(get(&fs, CLAUDE_PATH), first);
            assert_eq!(count_marked(&get_json(&fs, CLAUDE_PATH), "claude"), 1);
        }

        // ---- legacy upgrade -----------------------------------------------------

        #[test]
        fn install_upgrades_legacy_macos_entry_in_place() {
            let fs = mem();
            put(&fs, CLAUDE_PATH, &pretty(&legacy_claude_settings()));
            installer(&fs).install("claude").unwrap();
            let v = get_json(&fs, CLAUDE_PATH);
            assert_eq!(count_marked(&v, "claude"), 1);
            let groups = v["hooks"]["SessionStart"].as_array().unwrap();
            assert_eq!(groups.len(), 2, "legacy entry is replaced, not appended");
            assert_eq!(groups[0]["hooks"][0]["command"], "echo mine");
            assert_eq!(
                groups[1]["hooks"][0]["command"],
                json!(expected_command("claude", ATLAS))
            );
            assert!(!get(&fs, CLAUDE_PATH).contains("# atlasterm-integration:claude v1"));
            assert_eq!(v["model"], "opus");
        }

        #[test]
        fn refresh_upgrades_legacy_macos_entry() {
            let fs = mem();
            put(&fs, CLAUDE_PATH, &pretty(&legacy_claude_settings()));
            let messages = installer(&fs).refresh_installed();
            assert_eq!(messages.len(), 1, "{messages:?}");
            let v = get_json(&fs, CLAUDE_PATH);
            assert_eq!(
                v["hooks"]["SessionStart"][1]["hooks"][0]["command"],
                json!(expected_command("claude", ATLAS))
            );
            assert_eq!(v["hooks"]["SessionStart"][1]["hooks"][0]["timeout"], 10);
        }

        // ---- refresh ------------------------------------------------------------

        #[test]
        fn refresh_rewrites_moved_binary_path_and_keeps_other_keys() {
            let fs = mem();
            installer(&fs).install("claude").unwrap();
            installer(&fs).install("copilot").unwrap();
            // User tweaks the timeout; refresh must keep it.
            let mut v = get_json(&fs, CLAUDE_PATH);
            v["hooks"]["SessionStart"][0]["hooks"][0]["timeout"] = json!(30);
            put(&fs, CLAUDE_PATH, &pretty(&v));

            let moved = installer_with(&fs, env(&[]), OTHER_ATLAS, &HOOK_KINDS);
            let messages = moved.refresh_installed();
            assert_eq!(messages.len(), 2, "{messages:?}");

            let claude = get_json(&fs, CLAUDE_PATH);
            let entry = &claude["hooks"]["SessionStart"][0]["hooks"][0];
            assert_eq!(entry["command"], json!(expected_command("claude", OTHER_ATLAS)));
            assert_eq!(entry["timeout"], 30);
            assert_eq!(count_marked(&claude, "claude"), 1);

            let copilot = get_json(&fs, COPILOT_PATH);
            let entry = &copilot["hooks"]["sessionStart"][0];
            assert_eq!(entry["bash"], json!(expected_command("copilot", OTHER_ATLAS)));
            assert_eq!(entry["powershell"], json!(expected_ps_command("copilot", OTHER_ATLAS)));
        }

        #[test]
        fn refresh_never_adds_entries_or_creates_files() {
            let fs = mem();
            let codex_original = fixture("codex-hooks-orca.json");
            put(&fs, CODEX_PATH, &codex_original);
            put(&fs, CLAUDE_PATH, &fixture("claude-settings.json"));
            let claude_original = get(&fs, CLAUDE_PATH);

            let messages = installer(&fs).refresh_installed();
            assert!(messages.is_empty(), "{messages:?}");
            assert_eq!(get(&fs, CODEX_PATH), codex_original);
            assert_eq!(get(&fs, CLAUDE_PATH), claude_original);
            assert!(!exists(&fs, ANTIGRAVITY_PATH));
            assert!(!exists(&fs, COPILOT_PATH));
            assert!(!exists(&fs, &backup_of(CODEX_PATH)));
        }

        #[test]
        fn refresh_is_a_no_op_when_commands_already_match() {
            let fs = mem();
            let inst = installer(&fs);
            inst.install("antigravity").unwrap();
            let before = get(&fs, ANTIGRAVITY_PATH);
            assert!(inst.refresh_installed().is_empty());
            assert_eq!(get(&fs, ANTIGRAVITY_PATH), before);
        }

        #[test]
        fn refresh_skips_files_with_invalid_json() {
            let fs = mem();
            put(&fs, CODEX_PATH, "{ not json");
            installer(&fs).install("claude").unwrap();
            let moved = installer_with(&fs, env(&[]), OTHER_ATLAS, &HOOK_KINDS);
            let messages = moved.refresh_installed();
            assert_eq!(get(&fs, CODEX_PATH), "{ not json");
            assert!(get(&fs, CLAUDE_PATH).contains("Moved"));
            assert!(!messages.is_empty());
        }

        // ---- backup -------------------------------------------------------------

        #[test]
        fn backup_is_created_once_and_never_overwritten() {
            let fs = mem();
            let original = fixture("claude-settings.json");
            put(&fs, CLAUDE_PATH, &original);
            let inst = installer(&fs);
            inst.install("claude").unwrap();
            let bak = backup_of(CLAUDE_PATH);
            assert_eq!(get(&fs, &bak), original);

            // Later edits and re-installs must not touch the backup.
            put(&fs, CLAUDE_PATH, "{\"model\": \"sonnet\"}");
            inst.install("claude").unwrap();
            inst.uninstall("claude", false).unwrap();
            installer_with(&fs, env(&[]), OTHER_ATLAS, &HOOK_KINDS).install("claude").unwrap();
            assert_eq!(get(&fs, &bak), original);
        }

        #[test]
        fn install_into_missing_file_creates_no_backup() {
            let fs = mem();
            installer(&fs).install("codex").unwrap();
            assert!(exists(&fs, CODEX_PATH));
            assert!(!exists(&fs, &backup_of(CODEX_PATH)));
        }

        #[test]
        fn restore_backup_restores_and_deletes_it() {
            let fs = mem();
            let original = fixture("codex-hooks-orca.json");
            put(&fs, CODEX_PATH, &original);
            let inst = installer(&fs);
            inst.install("codex").unwrap();
            assert_ne!(get(&fs, CODEX_PATH), original);

            let bak = backup_of(CODEX_PATH);
            let msg = inst.uninstall("codex", true).unwrap();
            assert_eq!(msg, format!("Restored {CODEX_PATH} from {bak}"));
            assert_eq!(get(&fs, CODEX_PATH), original);
            assert!(!exists(&fs, &bak));
        }

        #[test]
        fn restore_without_backup_is_no_backup_error() {
            let fs = mem();
            put(&fs, CLAUDE_PATH, "{}");
            let err = installer(&fs).uninstall("claude", true).unwrap_err();
            assert!(matches!(err, IntegrationError::NoBackup { .. }), "{err:?}");
            assert_eq!(err.to_string(), format!("no backup at {}", backup_of(CLAUDE_PATH)));
            assert_eq!(get(&fs, CLAUDE_PATH), "{}");
        }

        // ---- malformed input ----------------------------------------------------

        fn assert_invalid_json_left_unchanged(kind: &str, path: &str, content: &str) {
            let fs = mem();
            put(&fs, path, content);
            let err = installer(&fs).install(kind).unwrap_err();
            assert!(matches!(err, IntegrationError::InvalidJson { .. }), "{kind}: {err:?}");
            assert_eq!(err.to_string(), format!("{path} is not valid JSON; left unchanged"));
            assert_eq!(get_bytes(&fs, path), content.as_bytes(), "{kind}: bytes changed");
            assert!(!exists(&fs, &backup_of(path)), "{kind}: no backup for a refused edit");
        }

        #[test]
        fn malformed_json_returns_invalid_json_and_leaves_bytes() {
            assert_invalid_json_left_unchanged("claude", CLAUDE_PATH, "{\"hooks\": ");
            assert_invalid_json_left_unchanged("codex", CODEX_PATH, "not json at all");
            assert_invalid_json_left_unchanged("antigravity", ANTIGRAVITY_PATH, "{,}");
            assert_invalid_json_left_unchanged("copilot", COPILOT_PATH, "{\"version\": 1,,}");
        }

        #[test]
        fn non_object_root_returns_invalid_json() {
            assert_invalid_json_left_unchanged("claude", CLAUDE_PATH, "[1, 2, 3]");
        }

        #[test]
        fn wrong_container_type_returns_invalid_json() {
            assert_invalid_json_left_unchanged("claude", CLAUDE_PATH, "{\"hooks\": []}");
            assert_invalid_json_left_unchanged(
                "codex",
                CODEX_PATH,
                "{\"hooks\": {\"SessionStart\": {}}}",
            );
            assert_invalid_json_left_unchanged(
                "antigravity",
                ANTIGRAVITY_PATH,
                "{\"atlasterm\": \"nope\"}",
            );
        }

        #[test]
        fn empty_or_whitespace_file_counts_as_empty_object() {
            for content in ["", "  \r\n\t "] {
                let fs = mem();
                put(&fs, CLAUDE_PATH, content);
                installer(&fs).install("claude").unwrap();
                let v = get_json(&fs, CLAUDE_PATH);
                assert_eq!(count_marked(&v, "claude"), 1);
                assert_eq!(v.as_object().unwrap().len(), 1, "only the hooks key: {v}");
            }
        }

        // ---- fixture preservation -----------------------------------------------

        #[test]
        fn claude_fixture_preserves_model_echo_mine_and_stop() {
            let fs = mem();
            put(&fs, CLAUDE_PATH, &fixture("claude-settings.json"));
            let inst = installer(&fs);
            inst.install("claude").unwrap();
            let original = fixture_json("claude-settings.json");
            let v = get_json(&fs, CLAUDE_PATH);
            assert_eq!(v["model"], "opus");
            assert_eq!(v["hooks"]["Stop"], original["hooks"]["Stop"]);
            assert_eq!(v["hooks"]["SessionStart"][0], original["hooks"]["SessionStart"][0]);

            inst.uninstall("claude", false).unwrap();
            assert_eq!(get_json(&fs, CLAUDE_PATH), original);
        }

        #[test]
        fn codex_fixture_preserves_orca_hooks() {
            let fs = mem();
            put(&fs, CODEX_PATH, &fixture("codex-hooks-orca.json"));
            let inst = installer(&fs);
            inst.install("codex").unwrap();
            let original = fixture_json("codex-hooks-orca.json");
            let v = get_json(&fs, CODEX_PATH);
            assert_eq!(v["hooks"]["UserPromptSubmit"], original["hooks"]["UserPromptSubmit"]);
            let groups = v["hooks"]["SessionStart"].as_array().unwrap();
            assert_eq!(groups.len(), 2);
            assert_eq!(groups[0], original["hooks"]["SessionStart"][0]);
            assert_eq!(
                groups[1],
                json!({ "hooks": [ {
                    "type": "command", "command": expected_command("codex", ATLAS), "timeout": 10
                } ] })
            );

            inst.uninstall("codex", false).unwrap();
            assert_eq!(get_json(&fs, CODEX_PATH), original);
        }

        #[test]
        fn antigravity_fixture_preserves_herdr_and_orca_status() {
            let fs = mem();
            put(&fs, ANTIGRAVITY_PATH, &fixture("gemini-hooks-herdr-orca.json"));
            let inst = installer(&fs);
            inst.install("antigravity").unwrap();
            let original = fixture_json("gemini-hooks-herdr-orca.json");
            let v = get_json(&fs, ANTIGRAVITY_PATH);
            assert_eq!(v["herdr"], original["herdr"]);
            assert_eq!(v["orca-status"], original["orca-status"]);
            assert_eq!(
                v["atlasterm"],
                json!({ "PreInvocation": [ {
                    "type": "command", "command": expected_command("antigravity", ATLAS), "timeout": 10
                } ] })
            );

            inst.uninstall("antigravity", false).unwrap();
            assert!(exists(&fs, ANTIGRAVITY_PATH), "other hook sets remain, file stays");
            assert_eq!(get_json(&fs, ANTIGRAVITY_PATH), original);
        }

        // ---- uninstall ----------------------------------------------------------

        #[test]
        fn uninstall_keeps_empty_claude_and_codex_files() {
            for (kind, path) in [("claude", CLAUDE_PATH), ("codex", CODEX_PATH)] {
                let fs = mem();
                let inst = installer(&fs);
                inst.install(kind).unwrap();
                let msg = inst.uninstall(kind, false).unwrap();
                assert_eq!(msg, format!("Removed {kind} integration from {path}"));
                assert!(exists(&fs, path), "{kind} file must be kept");
                assert_eq!(get_json(&fs, path), json!({}), "{kind}: empty containers pruned");
            }
        }

        #[test]
        fn uninstall_deletes_empty_antigravity_and_copilot_files() {
            for (kind, path) in [("antigravity", ANTIGRAVITY_PATH), ("copilot", COPILOT_PATH)] {
                let fs = mem();
                let inst = installer(&fs);
                inst.install(kind).unwrap();
                let msg = inst.uninstall(kind, false).unwrap();
                assert_eq!(msg, format!("Removed {kind} integration from {path}"));
                assert!(!exists(&fs, path), "{kind} file must be deleted");
            }
        }

        #[test]
        fn uninstall_keeps_copilot_file_with_user_keys() {
            let fs = mem();
            put(&fs, COPILOT_PATH, "{\"version\": 1, \"disableAllHooks\": false}");
            let inst = installer(&fs);
            inst.install("copilot").unwrap();
            inst.uninstall("copilot", false).unwrap();
            assert!(exists(&fs, COPILOT_PATH));
            assert_eq!(
                get_json(&fs, COPILOT_PATH),
                json!({ "version": 1, "disableAllHooks": false })
            );
        }

        #[test]
        fn uninstall_prunes_only_our_entry_from_a_shared_group() {
            let fs = mem();
            let shared = json!({ "hooks": { "SessionStart": [ { "hooks": [
                { "type": "command", "command": "echo mine", "timeout": 5 },
                { "type": "command", "command": expected_command("claude", ATLAS), "timeout": 10 }
            ] } ], "Stop": [ { "hooks": [ { "type": "command", "command": "echo stop" } ] } ] } });
            put(&fs, CLAUDE_PATH, &pretty(&shared));
            installer(&fs).uninstall("claude", false).unwrap();
            assert_eq!(
                get_json(&fs, CLAUDE_PATH),
                json!({ "hooks": {
                    "SessionStart": [ { "hooks": [ { "type": "command", "command": "echo mine", "timeout": 5 } ] } ],
                    "Stop": [ { "hooks": [ { "type": "command", "command": "echo stop" } ] } ]
                } })
            );
        }

        #[test]
        fn uninstall_when_not_installed_reports_and_leaves_file() {
            let fs = mem();
            let original = fixture("claude-settings.json");
            put(&fs, CLAUDE_PATH, &original);
            let inst = installer(&fs);
            assert_eq!(
                inst.uninstall("claude", false).unwrap(),
                "claude integration is not installed"
            );
            assert_eq!(get(&fs, CLAUDE_PATH), original);
            // Missing file too.
            assert_eq!(
                inst.uninstall("copilot", false).unwrap(),
                "copilot integration is not installed"
            );
            assert!(!exists(&fs, COPILOT_PATH));
        }

        // ---- unknown kinds ------------------------------------------------------

        #[test]
        fn unknown_kind_is_no_integration_error() {
            let fs = mem();
            let inst = installer(&fs);
            for kind in ["aider", "gemini", "nope"] {
                let err = inst.install(kind).unwrap_err();
                assert!(matches!(err, IntegrationError::NoIntegration { .. }), "{err:?}");
                assert_eq!(err.to_string(), format!("no integration for {kind}"));
                let err = inst.uninstall(kind, false).unwrap_err();
                assert!(matches!(err, IntegrationError::NoIntegration { .. }), "{err:?}");
                assert!(inst.config_path(kind).is_none());
            }
        }

        // ---- config paths and env overrides -------------------------------------

        // `config_path` may return `PathBuf` or `String`; normalise either.
        #[allow(clippy::useless_conversion)]
        fn config_path(inst: &atlasterm_core::integrations::IntegrationInstaller, kind: &str) -> PathBuf {
            inst.config_path(kind).map(PathBuf::from).expect("config path")
        }

        #[test]
        fn default_config_paths_live_under_userprofile() {
            let fs = mem();
            let inst = installer(&fs);
            assert_eq!(config_path(&inst, "claude"), PathBuf::from(CLAUDE_PATH));
            assert_eq!(config_path(&inst, "codex"), PathBuf::from(CODEX_PATH));
            assert_eq!(config_path(&inst, "antigravity"), PathBuf::from(ANTIGRAVITY_PATH));
            assert_eq!(config_path(&inst, "copilot"), PathBuf::from(COPILOT_PATH));
        }

        #[test]
        fn home_falls_back_to_homedrive_homepath() {
            let fs = mem();
            let e = bare_env(&[("HOMEDRIVE", "C:"), ("HOMEPATH", r"\Users\t")]);
            let inst = installer_with(&fs, e, ATLAS, &HOOK_KINDS);
            assert_eq!(config_path(&inst, "claude"), PathBuf::from(CLAUDE_PATH));
            assert_eq!(config_path(&inst, "antigravity"), PathBuf::from(ANTIGRAVITY_PATH));
        }

        #[test]
        fn claude_config_dir_override() {
            let fs = mem();
            let e = env(&[("CLAUDE_CONFIG_DIR", r"D:\cfg\claude")]);
            let inst = installer_with(&fs, e, ATLAS, &HOOK_KINDS);
            let path = r"D:\cfg\claude\settings.json";
            assert_eq!(config_path(&inst, "claude"), PathBuf::from(path));
            let msg = inst.install("claude").unwrap();
            assert_eq!(msg, format!("Installed claude integration v1 in {path}"));
            assert!(exists(&fs, path));
            assert!(!exists(&fs, CLAUDE_PATH));
        }

        #[test]
        fn empty_claude_config_dir_is_ignored() {
            let fs = mem();
            let inst = installer_with(&fs, env(&[("CLAUDE_CONFIG_DIR", "")]), ATLAS, &HOOK_KINDS);
            assert_eq!(config_path(&inst, "claude"), PathBuf::from(CLAUDE_PATH));
        }

        #[test]
        fn codex_home_override() {
            let fs = mem();
            let e = env(&[("CODEX_HOME", r"E:\codex-home")]);
            let inst = installer_with(&fs, e, ATLAS, &HOOK_KINDS);
            let path = r"E:\codex-home\hooks.json";
            assert_eq!(config_path(&inst, "codex"), PathBuf::from(path));
            inst.install("codex").unwrap();
            assert!(exists(&fs, path));
            assert!(!exists(&fs, CODEX_PATH));
        }

        #[test]
        fn copilot_home_override() {
            let fs = mem();
            let e = env(&[("COPILOT_HOME", r"F:\copilot")]);
            let inst = installer_with(&fs, e, ATLAS, &HOOK_KINDS);
            let path = r"F:\copilot\hooks\atlasterm.json";
            assert_eq!(config_path(&inst, "copilot"), PathBuf::from(path));
            inst.install("copilot").unwrap();
            assert!(exists(&fs, path));
            assert!(!exists(&fs, COPILOT_PATH));
        }

        #[test]
        fn overrides_do_not_move_antigravity() {
            let fs = mem();
            let e = env(&[
                ("CLAUDE_CONFIG_DIR", r"D:\a"),
                ("CODEX_HOME", r"D:\b"),
                ("COPILOT_HOME", r"D:\c"),
            ]);
            let inst = installer_with(&fs, e, ATLAS, &HOOK_KINDS);
            assert_eq!(config_path(&inst, "antigravity"), PathBuf::from(ANTIGRAVITY_PATH));
        }

        // ---- status -------------------------------------------------------------

        #[test]
        fn status_reports_one_camel_case_row_per_kind() {
            let fs = mem();
            let inst = installer_with(
                &fs,
                env(&[]),
                ATLAS,
                &["claude", "codex", "antigravity", "copilot", "aider"],
            );
            inst.install("codex").unwrap();
            let rows = statuses_json(&inst);
            let kinds: Vec<&str> = rows.iter().map(|r| r["kind"].as_str().unwrap()).collect();
            assert_eq!(kinds, ["claude", "codex", "antigravity", "copilot", "aider"]);

            let codex = &rows[1];
            assert_eq!(codex["mechanism"], "hook");
            assert_eq!(codex["installed"], true);
            assert_eq!(codex["version"], 1);
            assert_eq!(codex["configPath"].as_str().map(PathBuf::from), Some(PathBuf::from(CODEX_PATH)));
            assert!(codex.get("config_path").is_none(), "fields must be camelCase");
            assert!(codex["cliPath"].is_null(), "no CLI on this empty file system");

            let claude = &rows[0];
            assert_eq!(claude["mechanism"], "hook");
            assert_eq!(claude["installed"], false);
            assert!(claude["version"].is_null());

            let aider = &rows[4];
            assert_eq!(aider["mechanism"], "none");
            assert_eq!(aider["installed"], false);
            assert!(aider["configPath"].is_null());
        }

        #[test]
        fn status_with_invalid_json_is_not_installed() {
            let fs = mem();
            put(&fs, CLAUDE_PATH, "{ broken");
            let row = status_for(&installer(&fs), "claude");
            assert_eq!(row["installed"], false);
        }
    }
}
