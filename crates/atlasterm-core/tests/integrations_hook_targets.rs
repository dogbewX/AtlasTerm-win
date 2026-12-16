//! Acceptance tests for `integrations::hook_targets` (spec A.2–A.5, criteria 1–2).
//!
//! Targets are exercised through `IntegrationInstaller` against `MemoryFileSystem`,
//! then the written JSON is inspected.

#[path = "support/integrations.rs"]
mod support;

mod integrations {
    mod hook_targets {
        use crate::support::*;
        use atlasterm_core::integrations::AgentHookTarget;
        use serde_json::json;

        fn claude_entry(atlas: &str) -> serde_json::Value {
            json!({ "type": "command", "command": expected_command("claude", atlas), "timeout": 10 })
        }

        #[test]
        fn version_is_one() {
            assert_eq!(AgentHookTarget::VERSION, 1);
        }

        #[test]
        fn claude_install_into_missing_file_is_grouped_session_start() {
            let fs = mem();
            let inst = installer(&fs);
            let msg = inst.install("claude").expect("install claude");
            assert_eq!(
                msg,
                format!("Installed claude integration v1 in {CLAUDE_PATH}")
            );
            let expected = json!({ "hooks": { "SessionStart": [ { "hooks": [ claude_entry(ATLAS) ] } ] } });
            assert_eq!(get_json(&fs, CLAUDE_PATH), expected);
            // Pretty-printed, sorted keys, trailing newline.
            assert_eq!(get(&fs, CLAUDE_PATH), pretty(&expected));
        }

        #[test]
        fn codex_install_into_missing_file_is_grouped_and_has_trust_note() {
            let fs = mem();
            let inst = installer(&fs);
            let msg = inst.install("codex").expect("install codex");
            assert_eq!(
                msg,
                format!(
                    "Installed codex integration v1 in {CODEX_PATH}\nCodex will ask you to trust this hook the next time it starts."
                )
            );
            let expected = json!({ "hooks": { "SessionStart": [ { "hooks": [
                { "type": "command", "command": expected_command("codex", ATLAS), "timeout": 10 }
            ] } ] } });
            assert_eq!(get_json(&fs, CODEX_PATH), expected);
            assert_eq!(get(&fs, CODEX_PATH), pretty(&expected));
        }

        #[test]
        fn antigravity_install_into_missing_file_is_ungrouped_pre_invocation() {
            let fs = mem();
            let inst = installer(&fs);
            let msg = inst.install("antigravity").expect("install antigravity");
            assert_eq!(
                msg,
                format!("Installed antigravity integration v1 in {ANTIGRAVITY_PATH}")
            );
            let expected = json!({ "atlasterm": { "PreInvocation": [
                { "type": "command", "command": expected_command("antigravity", ATLAS), "timeout": 10 }
            ] } });
            assert_eq!(get_json(&fs, ANTIGRAVITY_PATH), expected);
            assert_eq!(get(&fs, ANTIGRAVITY_PATH), pretty(&expected));
        }

        #[test]
        fn copilot_install_into_missing_file_has_bash_powershell_timeout_sec_and_version() {
            let fs = mem();
            let inst = installer(&fs);
            let msg = inst.install("copilot").expect("install copilot");
            assert_eq!(
                msg,
                format!("Installed copilot integration v1 in {COPILOT_PATH}")
            );
            let expected = json!({
                "hooks": { "sessionStart": [ {
                    "type": "command",
                    "bash": expected_command("copilot", ATLAS),
                    "powershell": expected_ps_command("copilot", ATLAS),
                    "timeoutSec": 10
                } ] },
                "version": 1
            });
            assert_eq!(get_json(&fs, COPILOT_PATH), expected);
            assert_eq!(get(&fs, COPILOT_PATH), pretty(&expected));
        }

        #[test]
        fn copilot_entry_has_quoted_bash_and_ampersand_powershell_keys() {
            let fs = mem();
            installer(&fs).install("copilot").unwrap();
            let v = get_json(&fs, COPILOT_PATH);
            let entry = &v["hooks"]["sessionStart"][0];
            let bash = entry["bash"].as_str().expect("bash key");
            let ps = entry["powershell"].as_str().expect("powershell key");
            assert!(bash.starts_with('"'), "bash form must start with a quote: {bash}");
            assert!(ps.starts_with("& \""), "powershell form must start with & \": {ps}");
            assert!(entry.get("command").is_none(), "copilot uses bash/powershell, not command");
            assert!(entry.get("timeout").is_none(), "copilot uses timeoutSec");
        }

        #[test]
        fn no_generated_command_contains_bin_sh_syntax() {
            let fs = mem();
            let inst = installer(&fs);
            let paths = [CLAUDE_PATH, CODEX_PATH, ANTIGRAVITY_PATH, COPILOT_PATH];
            for (kind, path) in HOOK_KINDS.iter().zip(paths) {
                inst.install(kind).unwrap();
                let mut commands = command_strings(&get_json(&fs, path));
                commands.push(inst.hook_command(kind).expect("hook command"));
                assert!(!commands.is_empty());
                for cmd in commands {
                    for bad in FORBIDDEN_SH {
                        assert!(!cmd.contains(bad), "{kind} command contains {bad:?}: {cmd}");
                    }
                }
            }
        }

        #[test]
        fn hook_command_is_quoted_path_plus_marker_for_every_kind() {
            let fs = mem();
            let inst = installer(&fs);
            for kind in ["claude", "codex", "antigravity"] {
                assert_eq!(
                    inst.hook_command(kind).as_deref(),
                    Some(expected_command(kind, ATLAS).as_str())
                );
            }
            let copilot = inst.hook_command("copilot").expect("copilot command");
            assert!(copilot.contains("--hook-marker atlasterm-integration:copilot:v1"));
            assert!(copilot.contains("--agent copilot --stdin-json"));
        }

        #[test]
        fn atlas_path_with_spaces_stays_inside_one_quoted_token() {
            let fs = mem();
            let atlas = r"C:\Program Files\AtlasTerm\atlas.exe";
            let inst = installer_with(&fs, env(&[]), atlas, &HOOK_KINDS);
            assert_eq!(
                inst.hook_command("claude").unwrap(),
                format!(
                    "\"{atlas}\" pane report-agent-session --agent claude --stdin-json --hook-marker atlasterm-integration:claude:v1"
                )
            );
        }

        #[test]
        fn hook_command_is_none_for_kinds_without_a_target() {
            let fs = mem();
            let inst = installer(&fs);
            assert!(inst.hook_command("aider").is_none());
            assert!(inst.hook_command("gemini").is_none());
            assert!(inst.config_path("aider").is_none());
        }

        #[test]
        fn entry_marked_for_another_kind_is_not_ours() {
            let fs = mem();
            let foreign = json!({ "hooks": { "SessionStart": [ { "hooks": [ {
                "type": "command",
                "command": expected_command("codex", ATLAS),
                "timeout": 10
            } ] } ] } });
            put(&fs, CLAUDE_PATH, &pretty(&foreign));
            let inst = installer(&fs);
            assert_eq!(status_for(&inst, "claude")["installed"], false);

            inst.install("claude").unwrap();
            let v = get_json(&fs, CLAUDE_PATH);
            assert_eq!(count_marked(&v, "claude"), 1);
            assert_eq!(count_marked(&v, "codex"), 1, "the codex-marked entry must be kept");
            assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
        }

        #[test]
        fn installed_version_reads_new_marker_number() {
            let fs = mem();
            let v7 = json!({ "atlasterm": { "PreInvocation": [ {
                "type": "command",
                "command": format!("\"{ATLAS}\" pane report-agent-session --agent antigravity --stdin-json --hook-marker atlasterm-integration:antigravity:v7"),
                "timeout": 10
            } ] } });
            put(&fs, ANTIGRAVITY_PATH, &pretty(&v7));
            let status = status_for(&installer(&fs), "antigravity");
            assert_eq!(status["installed"], true);
            assert_eq!(status["version"], 7);
        }

        #[test]
        fn installed_version_reads_legacy_macos_marker() {
            let fs = mem();
            let mut legacy = legacy_claude_settings();
            let cmd = legacy["hooks"]["SessionStart"][1]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .replace("claude v1", "claude v3");
            legacy["hooks"]["SessionStart"][1]["hooks"][0]["command"] = json!(cmd);
            put(&fs, CLAUDE_PATH, &pretty(&legacy));
            let status = status_for(&installer(&fs), "claude");
            assert_eq!(status["installed"], true);
            assert_eq!(status["version"], 3);
        }

        #[test]
        fn marker_in_copilot_powershell_key_alone_is_recognised() {
            let fs = mem();
            let only_ps = json!({
                "hooks": { "sessionStart": [ {
                    "type": "command",
                    "bash": "echo something else",
                    "powershell": expected_ps_command("copilot", OTHER_ATLAS),
                    "timeoutSec": 10
                } ] },
                "version": 1
            });
            put(&fs, COPILOT_PATH, &pretty(&only_ps));
            let inst = installer(&fs);
            assert_eq!(status_for(&inst, "copilot")["installed"], true);
            inst.install("copilot").unwrap();
            let v = get_json(&fs, COPILOT_PATH);
            let list = v["hooks"]["sessionStart"].as_array().unwrap();
            assert_eq!(list.len(), 1, "marked entry is replaced in place, not appended");
            assert_eq!(list[0]["bash"], json!(expected_command("copilot", ATLAS)));
            assert_eq!(list[0]["powershell"], json!(expected_ps_command("copilot", ATLAS)));
        }

        #[test]
        fn grouped_install_appends_new_group_next_to_user_hooks() {
            let fs = mem();
            put(&fs, CLAUDE_PATH, &fixture("claude-settings.json"));
            installer(&fs).install("claude").unwrap();
            let mut expected = fixture_json("claude-settings.json");
            expected["hooks"]["SessionStart"]
                .as_array_mut()
                .unwrap()
                .push(json!({ "hooks": [ claude_entry(ATLAS) ] }));
            assert_eq!(get_json(&fs, CLAUDE_PATH), expected);
        }

        #[test]
        fn install_replaces_duplicate_marked_entries_with_one() {
            let fs = mem();
            let dupes = json!({ "atlasterm": { "PreInvocation": [
                { "type": "command", "command": expected_command("antigravity", OTHER_ATLAS), "timeout": 10 },
                { "type": "command", "command": "echo keep", "timeout": 3 },
                { "type": "command", "command": expected_command("antigravity", ATLAS), "timeout": 10 }
            ] } });
            put(&fs, ANTIGRAVITY_PATH, &pretty(&dupes));
            installer(&fs).install("antigravity").unwrap();
            let v = get_json(&fs, ANTIGRAVITY_PATH);
            assert_eq!(count_marked(&v, "antigravity"), 1);
            assert_eq!(
                v["atlasterm"]["PreInvocation"],
                json!([
                    { "type": "command", "command": expected_command("antigravity", ATLAS), "timeout": 10 },
                    { "type": "command", "command": "echo keep", "timeout": 3 }
                ])
            );
        }

        #[test]
        fn grouped_install_collapses_duplicate_marked_entries_across_groups() {
            let fs = mem();
            let mut settings = legacy_claude_settings();
            settings["hooks"]["SessionStart"]
                .as_array_mut()
                .unwrap()
                .push(json!({ "hooks": [ claude_entry(OTHER_ATLAS) ] }));
            put(&fs, CLAUDE_PATH, &pretty(&settings));
            installer(&fs).install("claude").unwrap();
            let v = get_json(&fs, CLAUDE_PATH);
            assert_eq!(count_marked(&v, "claude"), 1);
            let cmds = command_strings(&v);
            assert!(cmds.contains(&"echo mine".to_string()));
            assert!(cmds.contains(&expected_command("claude", ATLAS)));
            assert_eq!(v["model"], "opus");
        }

        #[test]
        fn install_adds_copilot_root_default_without_overriding_existing_version() {
            let fs = mem();
            put(&fs, COPILOT_PATH, "{\"version\": 2, \"hooks\": {}}");
            installer(&fs).install("copilot").unwrap();
            let v = get_json(&fs, COPILOT_PATH);
            assert_eq!(v["version"], 2, "existing root key wins over the default");
            assert_eq!(count_marked(&v, "copilot"), 1);
        }
    }
}
