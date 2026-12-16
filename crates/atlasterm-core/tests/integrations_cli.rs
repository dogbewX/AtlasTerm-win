//! Acceptance tests for `integrations::cli` (`IntegrationCli`, spec A.10, criterion 5).

#[path = "support/integrations.rs"]
mod support;

mod integrations {
    mod cli {
        use crate::support::*;
        use atlasterm_core::integrations::{IntegrationCli, IntegrationInstaller, MemoryFileSystem};
        use serde_json::Value;
        use std::sync::Arc;

        const ALL_KINDS: [&str; 5] = ["claude", "codex", "antigravity", "copilot", "aider"];

        /// Installer whose locator finds `claude` and `codex` in `C:\tools`.
        fn with_clis(found: &[&str]) -> (Arc<MemoryFileSystem>, IntegrationInstaller) {
            let fs = mem();
            for name in found {
                put(&fs, &format!(r"C:\tools\{name}.exe"), "x");
            }
            let inst = installer_with(&fs, env(&[("PATH", r"C:\tools")]), ATLAS, &ALL_KINDS);
            (fs, inst)
        }

        fn run(inst: &IntegrationInstaller, args: &[&str], json: bool) -> (String, i32) {
            IntegrationCli::run(&strings(args), inst, None, json)
        }

        fn parse(out: &str) -> Value {
            serde_json::from_str(out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"))
        }

        // ---- status -------------------------------------------------------------

        #[test]
        fn status_table_lists_every_kind() {
            let (_fs, inst) = with_clis(&["claude"]);
            inst.install("claude").unwrap();
            let (out, code) = run(&inst, &["status"], false);
            assert_eq!(code, 0, "{out}");
            let lines: Vec<&str> = out.lines().collect();
            assert_eq!(lines.len(), 5, "{out}");

            let claude = lines[0];
            assert!(claude.starts_with("claude"), "{claude}");
            assert!(claude.contains("hook"), "{claude}");
            assert!(claude.contains("installed v1"), "{claude}");
            assert!(claude.contains("found"), "{claude}");
            assert!(!claude.contains("not found"), "{claude}");
            assert!(claude.contains(CLAUDE_PATH), "{claude}");

            let codex = lines[1];
            assert!(codex.starts_with("codex"), "{codex}");
            assert!(codex.contains("not installed"), "{codex}");
            assert!(codex.contains("not found"), "{codex}");
            assert!(codex.contains(CODEX_PATH), "{codex}");

            let aider = lines[4];
            assert!(aider.starts_with("aider"), "{aider}");
            assert!(aider.contains("none"), "{aider}");
            assert!(aider.contains('\u{2014}'), "no-hook rows show an em dash: {aider}");
        }

        #[test]
        fn status_table_columns_are_aligned() {
            let (_fs, inst) = with_clis(&[]);
            let (out, _) = run(&inst, &["status"], false);
            // The mechanism column starts at the same offset on every row.
            let offsets: Vec<usize> = out
                .lines()
                .map(|l| {
                    let kind_end = l.find(' ').unwrap();
                    kind_end + l[kind_end..].find(|c: char| c != ' ').unwrap()
                })
                .collect();
            assert!(offsets.windows(2).all(|w| w[0] == w[1]), "{out}");
        }

        #[test]
        fn status_json_is_array_of_integration_status() {
            let (_fs, inst) = with_clis(&["codex"]);
            inst.install("copilot").unwrap();
            let (out, code) = run(&inst, &["status"], true);
            assert_eq!(code, 0, "{out}");
            let v = parse(&out);
            let rows = v.as_array().expect("array");
            assert_eq!(rows.len(), 5);
            assert_eq!(rows[0]["kind"], "claude");
            assert_eq!(rows[0]["mechanism"], "hook");
            assert_eq!(rows[1]["cliPath"], r"C:\tools\codex.exe");
            assert_eq!(rows[3]["installed"], true);
            assert_eq!(rows[3]["version"], 1);
            assert_eq!(rows[3]["configPath"], COPILOT_PATH);
            assert_eq!(rows[4]["mechanism"], "none");
        }

        // ---- install / uninstall ------------------------------------------------

        #[test]
        fn install_kind_plain() {
            let (fs, inst) = with_clis(&[]);
            let (out, code) = run(&inst, &["install", "claude"], false);
            assert_eq!(code, 0, "{out}");
            assert_eq!(out, format!("Installed claude integration v1 in {CLAUDE_PATH}"));
            assert_eq!(count_marked(&get_json(&fs, CLAUDE_PATH), "claude"), 1);
        }

        #[test]
        fn install_kind_json_shape() {
            let (_fs, inst) = with_clis(&[]);
            let (out, code) = run(&inst, &["install", "antigravity"], true);
            assert_eq!(code, 0, "{out}");
            let v = parse(&out);
            assert_eq!(v["ok"], true);
            assert_eq!(v["kind"], "antigravity");
            assert_eq!(
                v["message"],
                format!("Installed antigravity integration v1 in {ANTIGRAVITY_PATH}")
            );
            assert_eq!(v["configPath"], ANTIGRAVITY_PATH);
        }

        #[test]
        fn unknown_kind_exits_1_with_no_integration() {
            let (_fs, inst) = with_clis(&[]);
            let (out, code) = run(&inst, &["install", "aider"], false);
            assert_eq!(code, 1);
            assert!(out.contains("no integration for aider"), "{out}");

            let (out, code) = run(&inst, &["install", "aider"], true);
            assert_eq!(code, 1);
            let v = parse(&out);
            assert_eq!(v["ok"], false);
            assert_eq!(v["kind"], "aider");
            assert_eq!(v["error"], "no integration for aider");

            let (out, code) = run(&inst, &["uninstall", "nope"], false);
            assert_eq!(code, 1);
            assert!(out.contains("no integration for nope"), "{out}");
        }

        #[test]
        fn invalid_json_install_exits_1() {
            let (fs, inst) = with_clis(&[]);
            put(&fs, CLAUDE_PATH, "{ broken");
            let (out, code) = run(&inst, &["install", "claude"], true);
            assert_eq!(code, 1, "{out}");
            let v = parse(&out);
            assert_eq!(v["ok"], false);
            assert_eq!(v["error"], format!("{CLAUDE_PATH} is not valid JSON; left unchanged"));
            assert_eq!(get(&fs, CLAUDE_PATH), "{ broken");
        }

        #[test]
        fn missing_kind_exits_2() {
            let (_fs, inst) = with_clis(&[]);
            assert_eq!(run(&inst, &["install"], false).1, 2);
            assert_eq!(run(&inst, &["uninstall"], false).1, 2);
            assert_eq!(run(&inst, &["install"], true).1, 2);
        }

        #[test]
        fn unknown_subcommand_exits_2() {
            let (_fs, inst) = with_clis(&[]);
            assert_eq!(run(&inst, &["frobnicate"], false).1, 2);
            assert_eq!(run(&inst, &["frobnicate", "claude"], true).1, 2);
        }

        #[test]
        fn uninstall_kind_plain_and_json() {
            let (fs, inst) = with_clis(&[]);
            inst.install("copilot").unwrap();
            let (out, code) = run(&inst, &["uninstall", "copilot"], false);
            assert_eq!(code, 0, "{out}");
            assert_eq!(out, format!("Removed copilot integration from {COPILOT_PATH}"));
            assert!(!exists(&fs, COPILOT_PATH));

            inst.install("claude").unwrap();
            let (out, code) = run(&inst, &["uninstall", "claude"], true);
            assert_eq!(code, 0, "{out}");
            let v = parse(&out);
            assert_eq!(v["ok"], true);
            assert_eq!(v["kind"], "claude");
            assert_eq!(v["message"], format!("Removed claude integration from {CLAUDE_PATH}"));
            assert_eq!(v["configPath"], CLAUDE_PATH);
        }

        #[test]
        fn uninstall_restore_backup() {
            let (fs, inst) = with_clis(&[]);
            let original = fixture("claude-settings.json");
            put(&fs, CLAUDE_PATH, &original);
            inst.install("claude").unwrap();
            let (out, code) = run(&inst, &["uninstall", "claude", "--restore-backup"], false);
            assert_eq!(code, 0, "{out}");
            assert!(out.starts_with("Restored "), "{out}");
            assert_eq!(get(&fs, CLAUDE_PATH), original);
            assert!(!exists(&fs, &backup_of(CLAUDE_PATH)));

            let (out, code) = run(&inst, &["uninstall", "claude", "--restore-backup"], false);
            assert_eq!(code, 1);
            assert!(out.contains("no backup at"), "{out}");
        }

        // ---- install --detected -------------------------------------------------

        #[test]
        fn detected_with_no_clis_exits_0() {
            let (fs, inst) = with_clis(&[]);
            let (out, code) = run(&inst, &["install", "--detected", "--yes"], false);
            assert_eq!(code, 0);
            assert_eq!(out, "No agent CLIs found; nothing to install");
            assert!(!exists(&fs, CLAUDE_PATH));
        }

        #[test]
        fn detected_without_yes_or_confirm_exits_2_and_writes_nothing() {
            let (fs, inst) = with_clis(&["claude", "codex"]);
            let (out, code) = run(&inst, &["install", "--detected"], false);
            assert_eq!(code, 2);
            assert!(out.contains("pass --yes to install without asking"), "{out}");
            assert!(!exists(&fs, CLAUDE_PATH));
            assert!(!exists(&fs, CODEX_PATH));
        }

        #[test]
        fn detected_with_yes_installs_only_found_hook_kinds() {
            let (fs, inst) = with_clis(&["claude", "codex", "aider"]);
            let (out, code) = run(&inst, &["install", "--detected", "--yes"], false);
            assert_eq!(code, 0, "{out}");
            assert!(out.contains("Installed claude integration v1"), "{out}");
            assert!(out.contains("Installed codex integration v1"), "{out}");
            assert!(exists(&fs, CLAUDE_PATH));
            assert!(exists(&fs, CODEX_PATH));
            assert!(!exists(&fs, ANTIGRAVITY_PATH));
            assert!(!exists(&fs, COPILOT_PATH));
        }

        #[test]
        fn detected_uses_interactive_confirm() {
            let (fs, inst) = with_clis(&["copilot"]);
            let yes = |_: &str| true;
            let (out, code) = IntegrationCli::run(&strings(&["install", "--detected"]), &inst, Some(&yes), false);
            assert_eq!(code, 0, "{out}");
            assert!(exists(&fs, COPILOT_PATH));

            let (fs, inst) = with_clis(&["copilot"]);
            let no = |_: &str| false;
            let (out, code) = IntegrationCli::run(&strings(&["install", "--detected"]), &inst, Some(&no), false);
            assert_eq!(code, 0, "{out}");
            assert!(!exists(&fs, COPILOT_PATH));
        }

        #[test]
        fn detected_partial_failure_exits_1_but_installs_the_rest() {
            let (fs, inst) = with_clis(&["claude", "codex", "copilot"]);
            put(&fs, CODEX_PATH, "{ broken");
            let (out, code) = run(&inst, &["install", "--detected", "--yes"], false);
            assert_eq!(code, 1, "{out}");
            assert!(out.contains("not valid JSON"), "{out}");
            assert_eq!(count_marked(&get_json(&fs, CLAUDE_PATH), "claude"), 1);
            assert_eq!(count_marked(&get_json(&fs, COPILOT_PATH), "copilot"), 1);
            assert_eq!(get(&fs, CODEX_PATH), "{ broken");
        }

        #[test]
        fn detected_json_is_array_of_results() {
            let (fs, inst) = with_clis(&["claude", "codex"]);
            put(&fs, CODEX_PATH, "{ broken");
            let (out, code) = run(&inst, &["install", "--detected", "--yes"], true);
            assert_eq!(code, 1, "{out}");
            let v = parse(&out);
            let items = v.as_array().expect("array");
            assert_eq!(items.len(), 2);
            let claude = items.iter().find(|i| i["kind"] == "claude").unwrap();
            assert_eq!(claude["ok"], true);
            assert_eq!(claude["configPath"], CLAUDE_PATH);
            let codex = items.iter().find(|i| i["kind"] == "codex").unwrap();
            assert_eq!(codex["ok"], false);
            assert_eq!(codex["error"], format!("{CODEX_PATH} is not valid JSON; left unchanged"));
        }
    }
}
