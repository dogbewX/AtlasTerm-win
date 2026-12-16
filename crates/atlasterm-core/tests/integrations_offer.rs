//! Acceptance tests for `integrations::offer` (spec A.9, criterion 4).

#[path = "support/integrations.rs"]
mod support;

mod integrations {
    mod offer {
        use crate::support::*;
        use atlasterm_core::integrations::offer::{load_offered, mark_offered, pending_offer};
        use atlasterm_core::integrations::IntegrationStatus;
        use serde_json::json;
        use std::path::Path;

        fn status(v: serde_json::Value) -> IntegrationStatus {
            serde_json::from_value(v).expect("IntegrationStatus deserializes from camelCase JSON")
        }

        fn kinds_of(list: &[IntegrationStatus]) -> Vec<String> {
            list.iter()
                .map(|s| serde_json::to_value(s).unwrap()["kind"].as_str().unwrap().to_string())
                .collect()
        }

        fn sample() -> Vec<IntegrationStatus> {
            vec![
                // offered: hook, CLI found, not installed
                status(json!({ "kind": "claude", "mechanism": "hook", "installed": false,
                    "version": null, "configPath": CLAUDE_PATH, "cliPath": r"C:\npm\claude.cmd", "note": null })),
                // installed already
                status(json!({ "kind": "codex", "mechanism": "hook", "installed": true,
                    "version": 1, "configPath": CODEX_PATH, "cliPath": r"C:\bin\codex.exe", "note": null })),
                // CLI missing
                status(json!({ "kind": "antigravity", "mechanism": "hook", "installed": false,
                    "version": null, "configPath": ANTIGRAVITY_PATH, "cliPath": null, "note": null })),
                // offered: hook, CLI found, not installed
                status(json!({ "kind": "copilot", "mechanism": "hook", "installed": false,
                    "version": null, "configPath": COPILOT_PATH, "cliPath": r"C:\npm\copilot.cmd", "note": null })),
                // no hook mechanism
                status(json!({ "kind": "aider", "mechanism": "none", "installed": false,
                    "version": null, "configPath": null, "cliPath": r"C:\bin\aider.exe", "note": null })),
            ]
        }

        #[test]
        fn pending_offer_keeps_found_uninstalled_hook_kinds() {
            let pending = pending_offer(&sample(), &[]);
            assert_eq!(kinds_of(&pending), strings(&["claude", "copilot"]));
        }

        #[test]
        fn pending_offer_drops_already_offered_kinds() {
            let pending = pending_offer(&sample(), &strings(&["copilot"]));
            assert_eq!(kinds_of(&pending), strings(&["claude"]));
            let none = pending_offer(&sample(), &strings(&["claude", "copilot"]));
            assert!(none.is_empty());
        }

        #[test]
        fn pending_offer_from_real_installer_status() {
            let fs = mem();
            put(&fs, r"C:\tools\claude.exe", "x");
            put(&fs, r"C:\tools\codex.exe", "x");
            let inst = installer_with(&fs, env(&[("PATH", r"C:\tools")]), ATLAS, &HOOK_KINDS);
            inst.install("codex").unwrap();
            let pending = pending_offer(&inst.status(), &[]);
            assert_eq!(kinds_of(&pending), strings(&["claude"]));
        }

        #[test]
        fn load_offered_missing_file_is_empty() {
            let fs = mem();
            assert!(load_offered(&*fs, Path::new(OFFER_CONFIG)).is_empty());
        }

        #[test]
        fn load_offered_malformed_file_is_empty() {
            let fs = mem();
            put(&fs, OFFER_CONFIG, "{ nope");
            assert!(load_offered(&*fs, Path::new(OFFER_CONFIG)).is_empty());
            put(&fs, OFFER_CONFIG, "[1,2]");
            assert!(load_offered(&*fs, Path::new(OFFER_CONFIG)).is_empty());
        }

        #[test]
        fn load_offered_reads_the_array() {
            let fs = mem();
            put(&fs, OFFER_CONFIG, r#"{"theme":"dark","offered_integrations":["claude","codex"]}"#);
            assert_eq!(
                load_offered(&*fs, Path::new(OFFER_CONFIG)),
                strings(&["claude", "codex"])
            );
        }

        #[test]
        fn mark_offered_creates_missing_file() {
            let fs = mem();
            mark_offered(&*fs, Path::new(OFFER_CONFIG), &strings(&["claude", "copilot"]))
                .expect("mark offered");
            assert!(exists(&fs, OFFER_CONFIG));
            assert_eq!(
                get_json(&fs, OFFER_CONFIG),
                json!({ "offered_integrations": ["claude", "copilot"] })
            );
            assert_eq!(
                load_offered(&*fs, Path::new(OFFER_CONFIG)),
                strings(&["claude", "copilot"])
            );
        }

        #[test]
        fn mark_offered_preserves_other_keys_and_dedups_in_order() {
            let fs = mem();
            put(
                &fs,
                OFFER_CONFIG,
                r#"{"eula_accepted":true,"default_folder":"C:\\w","nested":{"a":[1,2]},"offered_integrations":["codex"]}"#,
            );
            mark_offered(
                &*fs,
                Path::new(OFFER_CONFIG),
                &strings(&["claude", "codex", "claude", "copilot"]),
            )
            .expect("mark offered");
            let v = get_json(&fs, OFFER_CONFIG);
            assert_eq!(v["eula_accepted"], true);
            assert_eq!(v["default_folder"], r"C:\w");
            assert_eq!(v["nested"], json!({ "a": [1, 2] }));
            assert_eq!(v["offered_integrations"], json!(["codex", "claude", "copilot"]));
            assert_eq!(v.as_object().unwrap().len(), 4);
        }

        #[test]
        fn mark_offered_twice_is_stable() {
            let fs = mem();
            let path = Path::new(OFFER_CONFIG);
            mark_offered(&*fs, path, &strings(&["claude"])).unwrap();
            mark_offered(&*fs, path, &strings(&["claude"])).unwrap();
            assert_eq!(load_offered(&*fs, path), strings(&["claude"]));
        }

        #[test]
        fn mark_offered_refuses_malformed_file() {
            let fs = mem();
            put(&fs, OFFER_CONFIG, "{ \"theme\": ");
            let result = mark_offered(&*fs, Path::new(OFFER_CONFIG), &strings(&["claude"]));
            assert!(result.is_err(), "malformed config.json must not be overwritten");
            assert_eq!(get(&fs, OFFER_CONFIG), "{ \"theme\": ");
        }
    }
}
