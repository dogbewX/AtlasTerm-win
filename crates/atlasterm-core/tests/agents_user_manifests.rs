//! Acceptance tests for `agents::user_manifests` and `AgentDetector::set_manifests`
//! (spec A.7, criterion 4).
//!
//! Run with `cargo test -p atlasterm-core agents::user_manifests`.

#[path = "support/prefs.rs"]
mod support;

mod agents {
    mod user_manifests {
        use crate::support::*;
        use atlasterm_core::agents::{
            bundled_manifests, load_user_manifests, merge_manifests, AgentManifest,
        };
        use serde_json::json;

        fn manifest_json(id: &str, display: &str, regex: &str) -> String {
            json!({
                "id": id,
                "displayName": display,
                "processNames": [id],
                "launchCommand": [id, "--flag"],
                "patterns": [
                    { "state": "idle", "regex": regex, "scope": "last", "lines": 3, "note": "prompt" }
                ]
            })
            .to_string()
        }

        fn ids(list: &[AgentManifest]) -> Vec<String> {
            list.iter().map(|m| m.id.clone()).collect()
        }

        #[test]
        fn missing_dir_gives_bundled_seventeen() {
            let dir = temp_dir("um-missing").join("agents");
            let (user, errors) = load_user_manifests(&dir);
            assert!(user.is_empty());
            assert!(errors.is_empty());
            let bundled = bundled_manifests().unwrap();
            let merged = merge_manifests(bundled.clone(), user);
            assert_eq!(merged.len(), 17);
            assert_eq!(merged, bundled);
        }

        #[test]
        fn user_claude_replaces_bundled_at_same_index() {
            let dir = temp_dir("um-replace");
            write(
                &dir.join("claude.json"),
                &manifest_json("claude", "My Claude", r"^\s*>\s*$"),
            );
            let (user, errors) = load_user_manifests(&dir);
            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(ids(&user), strings(&["claude"]));

            let bundled = bundled_manifests().unwrap();
            let idx = bundled
                .iter()
                .position(|m| m.id == "claude")
                .expect("bundled claude");
            let merged = merge_manifests(bundled.clone(), user);
            assert_eq!(merged.len(), 17);
            assert_eq!(merged[idx].id, "claude");
            assert_eq!(merged[idx].display_name, "My Claude");
            assert_eq!(merged[idx].launch_command, strings(&["claude", "--flag"]));
            assert_eq!(
                merged.iter().filter(|m| m.id == "claude").count(),
                1,
                "no duplicate claude"
            );
            // Every other entry stays where it was.
            for (i, m) in merged.iter().enumerate() {
                if i != idx {
                    assert_eq!(m, &bundled[i]);
                }
            }
        }

        #[test]
        fn new_ids_appended_in_file_order() {
            let dir = temp_dir("um-append");
            write(
                &dir.join("b-zeta.json"),
                &manifest_json("zeta", "Zeta", "^z$"),
            );
            write(
                &dir.join("a-alpha.json"),
                &manifest_json("alpha", "Alpha", "^a$"),
            );
            let (user, errors) = load_user_manifests(&dir);
            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(ids(&user), strings(&["alpha", "zeta"]), "name order");

            let merged = merge_manifests(bundled_manifests().unwrap(), user);
            assert_eq!(merged.len(), 19);
            assert_eq!(merged[17].id, "alpha");
            assert_eq!(merged[18].id, "zeta");
        }

        #[test]
        fn invalid_json_and_invalid_regex_reported_and_skipped() {
            let dir = temp_dir("um-errors");
            write(&dir.join("bad-json.json"), "{ \"id\": ");
            write(
                &dir.join("bad-regex.json"),
                &manifest_json("broken", "Broken", "(unclosed"),
            );
            write(
                &dir.join("good.json"),
                &manifest_json("goodagent", "Good", "^g$"),
            );
            let (user, errors) = load_user_manifests(&dir);
            assert_eq!(ids(&user), strings(&["goodagent"]));
            assert_eq!(errors.len(), 2, "{errors:?}");
            let files: Vec<String> = errors.iter().map(|e| format!("{:?}", e.file)).collect();
            assert!(
                files.iter().any(|f| f.contains("bad-json.json")),
                "{files:?}"
            );
            assert!(
                files.iter().any(|f| f.contains("bad-regex.json")),
                "{files:?}"
            );
            for e in &errors {
                assert!(!e.message.to_string().trim().is_empty());
            }
        }

        #[test]
        fn non_json_files_ignored() {
            let dir = temp_dir("um-nonjson");
            write(&dir.join("notes.txt"), "{ nope");
            write(
                &dir.join("claude.json.bak"),
                &manifest_json("claude", "Backup", "^x$"),
            );
            write(&dir.join("README.md"), "# hi");
            let (user, errors) = load_user_manifests(&dir);
            assert!(user.is_empty());
            assert!(errors.is_empty(), "{errors:?}");
        }
    }

    mod detector_set_manifests {
        use atlasterm_core::agents::{
            compiled_bundled_manifests, AgentDetector, ProcessInfoRecord, ProcessTreeProvider,
        };
        use std::sync::Arc;

        struct EmptyTree;
        impl ProcessTreeProvider for EmptyTree {
            fn snapshot(&self) -> Vec<ProcessInfoRecord> {
                Vec::new()
            }
            fn is_alive(&self, _pid: u32) -> bool {
                false
            }
        }

        #[test]
        fn set_manifests_replaces_list() {
            let mut detector = AgentDetector::new(
                compiled_bundled_manifests(),
                Arc::new(EmptyTree),
                Arc::new(|| 0u64),
            );
            assert_eq!(detector.manifests().len(), 17);
            let only_claude: Vec<_> = compiled_bundled_manifests()
                .into_iter()
                .filter(|m| m.manifest.id == "claude")
                .collect();
            detector.set_manifests(only_claude);
            assert_eq!(detector.manifests().len(), 1);
            assert_eq!(detector.manifests()[0].manifest.id, "claude");
        }
    }
}
