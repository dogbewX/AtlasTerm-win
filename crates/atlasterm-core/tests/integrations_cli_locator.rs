//! Acceptance tests for `integrations::cli_locator` (spec A.7, criterion 4).
//!
//! `AgentCLILocator` is observed through `IntegrationInstaller::status()`'s
//! `cliPath`, which the spec says comes from the locator.

#[path = "support/integrations.rs"]
mod support;

mod integrations {
    mod cli_locator {
        use crate::support::*;
        use std::collections::HashMap;
        use std::path::PathBuf;

        const LOCALAPPDATA: &str = r"C:\Users\t\AppData\Local";
        const APPDATA: &str = r"C:\Users\t\AppData\Roaming";

        fn base_env(path: &str, pathext: Option<&str>) -> HashMap<String, String> {
            let mut e = env(&[
                ("PATH", path),
                ("LOCALAPPDATA", LOCALAPPDATA),
                ("APPDATA", APPDATA),
            ]);
            if let Some(ext) = pathext {
                e.insert("PATHEXT".to_string(), ext.to_string());
            }
            e
        }

        fn cli_path(
            fs: &std::sync::Arc<atlasterm_core::integrations::MemoryFileSystem>,
            e: HashMap<String, String>,
            kind: &str,
        ) -> Option<PathBuf> {
            let inst = installer_with(fs, e, ATLAS, &HOOK_KINDS);
            status_for(&inst, kind)["cliPath"].as_str().map(PathBuf::from)
        }

        const PATHEXT: &str = ".COM;.EXE;.BAT;.CMD;.VBS;.JS;.MSC;.PS1";

        #[test]
        fn claude_cmd_resolved_from_path_and_pathext() {
            let fs = mem();
            put(&fs, r"C:\Program Files\nodejs\claude.cmd", "@echo off");
            let e = base_env(r"C:\Windows\system32;;C:\Program Files\nodejs", Some(PATHEXT));
            assert_eq!(
                cli_path(&fs, e, "claude"),
                Some(PathBuf::from(r"C:\Program Files\nodejs\claude.cmd"))
            );
        }

        #[test]
        fn quoted_path_entries_are_trimmed() {
            let fs = mem();
            put(&fs, r"C:\Program Files\nodejs\claude.cmd", "@echo off");
            let e = base_env(r#"C:\Windows;"C:\Program Files\nodejs""#, Some(PATHEXT));
            assert_eq!(
                cli_path(&fs, e, "claude"),
                Some(PathBuf::from(r"C:\Program Files\nodejs\claude.cmd"))
            );
        }

        #[test]
        fn pathext_order_prefers_exe_over_cmd() {
            let fs = mem();
            put(&fs, r"C:\tools\codex.cmd", "x");
            put(&fs, r"C:\tools\codex.exe", "x");
            let e = base_env(r"C:\tools", Some(PATHEXT));
            assert_eq!(
                cli_path(&fs, e, "codex"),
                Some(PathBuf::from(r"C:\tools\codex.exe"))
            );
        }

        #[test]
        fn earlier_path_entry_wins() {
            let fs = mem();
            put(&fs, r"C:\first\claude.cmd", "x");
            put(&fs, r"C:\second\claude.exe", "x");
            let e = base_env(r"C:\first;C:\second", Some(PATHEXT));
            assert_eq!(
                cli_path(&fs, e, "claude"),
                Some(PathBuf::from(r"C:\first\claude.cmd"))
            );
        }

        #[test]
        fn missing_pathext_falls_back_to_default_extensions() {
            let fs = mem();
            put(&fs, r"C:\tools\claude.cmd", "x");
            let e = base_env(r"C:\tools", None);
            assert_eq!(
                cli_path(&fs, e, "claude"),
                Some(PathBuf::from(r"C:\tools\claude.cmd"))
            );
        }

        #[test]
        fn extensions_outside_the_allowed_list_are_ignored() {
            let fs = mem();
            put(&fs, r"C:\tools\claude.vbs", "x");
            let e = base_env(r"C:\tools", Some(PATHEXT));
            assert_eq!(cli_path(&fs, e, "claude"), None);
        }

        #[test]
        fn bare_name_is_tried_last() {
            let fs = mem();
            put(&fs, r"C:\tools\codex", "x");
            let e = base_env(r"C:\tools", Some(PATHEXT));
            assert_eq!(cli_path(&fs, e, "codex"), Some(PathBuf::from(r"C:\tools\codex")));
        }

        #[test]
        fn antigravity_uses_agy_under_localappdata_programs() {
            let fs = mem();
            put(&fs, r"C:\Users\t\AppData\Local\Programs\agy\agy.exe", "x");
            let e = base_env(r"C:\Windows", Some(PATHEXT));
            assert_eq!(
                cli_path(&fs, e, "antigravity"),
                Some(PathBuf::from(r"C:\Users\t\AppData\Local\Programs\agy\agy.exe"))
            );
        }

        #[test]
        fn agy_found_directly_in_programs_and_in_programs_bin() {
            let fs = mem();
            put(&fs, r"C:\Users\t\AppData\Local\Programs\agy.exe", "x");
            let e = base_env("", Some(PATHEXT));
            assert_eq!(
                cli_path(&fs, e, "antigravity"),
                Some(PathBuf::from(r"C:\Users\t\AppData\Local\Programs\agy.exe"))
            );

            let fs = mem();
            put(&fs, r"C:\Users\t\AppData\Local\Programs\agy\bin\agy.exe", "x");
            let e = base_env("", Some(PATHEXT));
            assert_eq!(
                cli_path(&fs, e, "antigravity"),
                Some(PathBuf::from(r"C:\Users\t\AppData\Local\Programs\agy\bin\agy.exe"))
            );
        }

        #[test]
        fn copilot_cmd_under_appdata_npm() {
            let fs = mem();
            put(&fs, r"C:\Users\t\AppData\Roaming\npm\copilot.cmd", "x");
            let e = base_env(r"C:\Windows", Some(PATHEXT));
            assert_eq!(
                cli_path(&fs, e, "copilot"),
                Some(PathBuf::from(r"C:\Users\t\AppData\Roaming\npm\copilot.cmd"))
            );
        }

        #[test]
        fn path_beats_appdata_npm() {
            let fs = mem();
            put(&fs, r"C:\Users\t\AppData\Roaming\npm\copilot.cmd", "x");
            put(&fs, r"C:\bin\copilot.exe", "x");
            let e = base_env(r"C:\bin", Some(PATHEXT));
            assert_eq!(
                cli_path(&fs, e, "copilot"),
                Some(PathBuf::from(r"C:\bin\copilot.exe"))
            );
        }

        #[test]
        fn home_local_bin_and_cargo_bin_are_searched() {
            let fs = mem();
            put(&fs, r"C:\Users\t\.local\bin\claude.exe", "x");
            put(&fs, r"C:\Users\t\.cargo\bin\codex.exe", "x");
            let e = base_env("", Some(PATHEXT));
            assert_eq!(
                cli_path(&fs, e.clone(), "claude"),
                Some(PathBuf::from(r"C:\Users\t\.local\bin\claude.exe"))
            );
            assert_eq!(
                cli_path(&fs, e, "codex"),
                Some(PathBuf::from(r"C:\Users\t\.cargo\bin\codex.exe"))
            );
        }

        #[test]
        fn miss_returns_none() {
            let fs = mem();
            put(&fs, r"C:\tools\notclaude.exe", "x");
            let e = base_env(r"C:\tools;C:\Windows", Some(PATHEXT));
            for kind in HOOK_KINDS {
                assert_eq!(cli_path(&fs, e.clone(), kind), None, "{kind}");
            }
        }

        #[test]
        fn launch_command_name_not_kind_is_searched() {
            // antigravity's launch command is `agy`; an `antigravity.exe` must not match.
            let fs = mem();
            put(&fs, r"C:\tools\antigravity.exe", "x");
            let e = base_env(r"C:\tools", Some(PATHEXT));
            assert_eq!(cli_path(&fs, e, "antigravity"), None);
        }
    }
}
