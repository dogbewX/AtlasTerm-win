//! Acceptance tests for `integrations::hook_payload` (spec A.8, criterion 3).

#[path = "support/integrations.rs"]
mod support;

mod integrations {
    mod hook_payload {
        use crate::support::*;
        use atlasterm_core::integrations::hook_payload::{
            default_fields, default_session_env, resume_command, session_id,
        };
        use std::collections::HashMap;

        fn none_env() -> HashMap<String, String> {
            HashMap::new()
        }

        fn sid(stdin: &str, kind: &str) -> Option<String> {
            session_id(stdin.as_bytes(), kind, &[], None, &none_env())
        }

        #[test]
        fn claude_and_codex_read_session_id() {
            let payload = r#"{"session_id":"abc-123","hook_event_name":"SessionStart","cwd":"C:\\w"}"#;
            assert_eq!(sid(payload, "claude").as_deref(), Some("abc-123"));
            assert_eq!(sid(payload, "codex").as_deref(), Some("abc-123"));
        }

        #[test]
        fn antigravity_reads_conversation_id() {
            let payload = r#"{"conversationId":"conv.42","session_id":"wrong"}"#;
            assert_eq!(sid(payload, "antigravity").as_deref(), Some("conv.42"));
        }

        #[test]
        fn copilot_reads_session_id_camel_case() {
            let payload = r#"{"sessionId":"cp-9","session_id":"wrong"}"#;
            assert_eq!(sid(payload, "copilot").as_deref(), Some("cp-9"));
        }

        #[test]
        fn per_agent_default_field_does_not_leak_between_kinds() {
            assert_eq!(sid(r#"{"sessionId":"cp-9"}"#, "claude"), None);
            assert_eq!(sid(r#"{"session_id":"x1"}"#, "copilot"), None);
            assert_eq!(sid(r#"{"session_id":"x1"}"#, "antigravity"), None);
            assert_eq!(sid(r#"{"session_id":"x1"}"#, "aider"), None);
        }

        #[test]
        fn default_fields_per_kind() {
            let f = |k: &str| -> Vec<String> {
                default_fields(k).iter().map(|s| s.to_string()).collect()
            };
            assert_eq!(f("claude"), strings(&["session_id"]));
            assert_eq!(f("codex"), strings(&["session_id"]));
            assert_eq!(f("antigravity"), strings(&["conversationId"]));
            assert_eq!(f("copilot"), strings(&["sessionId"]));
            assert!(f("aider").is_empty());
        }

        #[test]
        fn default_session_env_only_for_antigravity() {
            let f = |k: &str| -> Option<String> { default_session_env(k).map(|s| s.to_string()) };
            assert_eq!(f("antigravity"), Some("ANTIGRAVITY_CONVERSATION_ID".to_string()));
            assert_eq!(f("claude"), None);
            assert_eq!(f("copilot"), None);
        }

        #[test]
        fn field_override_replaces_defaults_in_order() {
            let payload = br#"{"session_id":"default","a":"","b":"from-b","c":"from-c"}"#;
            let fields = strings(&["a", "b", "c"]);
            assert_eq!(
                session_id(payload, "claude", &fields, None, &none_env()).as_deref(),
                Some("from-b"),
                "first non-empty field wins"
            );
            let only_missing = strings(&["nope"]);
            assert_eq!(
                session_id(payload, "claude", &only_missing, None, &none_env()),
                None,
                "an explicit field list replaces the defaults"
            );
        }

        #[test]
        fn non_string_field_is_skipped() {
            let payload = br#"{"id":42,"name":"named-1"}"#;
            let fields = strings(&["id", "name"]);
            assert_eq!(
                session_id(payload, "claude", &fields, None, &none_env()).as_deref(),
                Some("named-1")
            );
            assert_eq!(sid(r#"{"session_id":42}"#, "claude"), None);
        }

        #[test]
        fn session_env_flag_wins_over_stdin() {
            let e = bare_env(&[("MY_SESSION", "env-1")]);
            let payload = br#"{"session_id":"stdin-1"}"#;
            assert_eq!(
                session_id(payload, "claude", &[], Some("MY_SESSION"), &e).as_deref(),
                Some("env-1")
            );
        }

        #[test]
        fn default_antigravity_env_wins_over_stdin() {
            let e = bare_env(&[("ANTIGRAVITY_CONVERSATION_ID", "agy-env")]);
            let payload = br#"{"conversationId":"agy-stdin"}"#;
            assert_eq!(
                session_id(payload, "antigravity", &[], None, &e).as_deref(),
                Some("agy-env")
            );
        }

        #[test]
        fn empty_env_var_falls_back_to_stdin() {
            let e = bare_env(&[("ANTIGRAVITY_CONVERSATION_ID", ""), ("MY_SESSION", "")]);
            assert_eq!(
                session_id(br#"{"conversationId":"agy-stdin"}"#, "antigravity", &[], None, &e)
                    .as_deref(),
                Some("agy-stdin")
            );
            assert_eq!(
                session_id(br#"{"session_id":"s1"}"#, "claude", &[], Some("MY_SESSION"), &e)
                    .as_deref(),
                Some("s1")
            );
        }

        #[test]
        fn session_env_flag_replaces_default_env() {
            let e = bare_env(&[("ANTIGRAVITY_CONVERSATION_ID", "default-env"), ("OTHER", "other-env")]);
            assert_eq!(
                session_id(b"", "antigravity", &[], Some("OTHER"), &e).as_deref(),
                Some("other-env")
            );
        }

        #[test]
        fn invalid_env_value_is_rejected() {
            let e = bare_env(&[("ANTIGRAVITY_CONVERSATION_ID", "bad id!")]);
            assert_eq!(session_id(b"", "antigravity", &[], None, &e), None);
        }

        #[test]
        fn rejects_bad_ids() {
            assert_eq!(sid(r#"{"session_id":"bad id!"}"#, "claude"), None);
            assert_eq!(sid(r#"{"session_id":""}"#, "claude"), None);
            let long = "a".repeat(129);
            assert_eq!(sid(&format!(r#"{{"session_id":"{long}"}}"#), "claude"), None);
            assert_eq!(sid(r#"{"session_id":"a/b"}"#, "claude"), None);
            assert_eq!(sid(r#"{"session_id":"a;rm -rf"}"#, "claude"), None);
        }

        #[test]
        fn accepts_valid_ids() {
            assert_eq!(
                sid(r#"{"session_id":"abc-123.x:y_z"}"#, "claude").as_deref(),
                Some("abc-123.x:y_z")
            );
            let max = "Z".repeat(128);
            assert_eq!(
                sid(&format!(r#"{{"session_id":"{max}"}}"#), "claude").as_deref(),
                Some(max.as_str())
            );
            assert_eq!(
                sid(r#"{"session_id":"0f8e2c1a-7b6d-4e3f-9a2b-1c0d9e8f7a6b"}"#, "codex").as_deref(),
                Some("0f8e2c1a-7b6d-4e3f-9a2b-1c0d9e8f7a6b")
            );
        }

        #[test]
        fn non_object_or_garbage_stdin_is_none() {
            for stdin in [
                "",
                "garbage",
                "[\"session_id\"]",
                "\"abc\"",
                "42",
                "null",
                "{\"session_id\": ",
            ] {
                assert_eq!(sid(stdin, "claude"), None, "stdin {stdin:?}");
            }
            assert_eq!(
                session_id(&[0xff, 0xfe, 0x00], "claude", &[], None, &none_env()),
                None
            );
        }

        #[test]
        fn antigravity_resume_command() {
            assert_eq!(
                resume_command("antigravity", "conv-1"),
                Some(strings(&["agy", "--conversation", "conv-1"]))
            );
        }

        #[test]
        fn resume_commands_for_other_hook_kinds() {
            assert_eq!(
                resume_command("claude", "s1"),
                Some(strings(&["claude", "--resume", "s1"]))
            );
            assert_eq!(
                resume_command("codex", "s1"),
                Some(strings(&["codex", "resume", "s1"]))
            );
            assert_eq!(
                resume_command("copilot", "s1"),
                Some(strings(&["copilot", "--resume=s1"]))
            );
        }

        #[test]
        fn resume_command_none_without_template_or_manifest() {
            assert_eq!(resume_command("aider", "s1"), None);
            assert_eq!(resume_command("no-such-agent", "s1"), None);
        }
    }
}

/// Criterion 6: the antigravity manifest already carries its resume template.
#[test]
fn antigravity_manifest_has_resume_command_line() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
        .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string());
    let path = std::path::PathBuf::from(manifest_dir)
        .join("assets")
        .join("manifests")
        .join("antigravity.json");
    let text = std::fs::read_to_string(path).expect("antigravity manifest");
    let needle = r#""resumeCommand": ["agy", "--conversation", "{id}"]"#;
    assert_eq!(text.matches(needle).count(), 1);
}
