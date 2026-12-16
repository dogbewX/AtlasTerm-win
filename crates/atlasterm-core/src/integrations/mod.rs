//! Bundled agent hook integrations: the `FileSystem` seam, the four hook targets, the installer,
//! hook payload parsing, CLI location, first-launch offer state and `atlas integration`.

pub mod cli;
pub mod cli_locator;
pub mod file_system;
pub mod hook_payload;
pub mod hook_targets;
pub mod installer;
pub mod offer;

pub use cli::IntegrationCli;
pub use cli_locator::AgentCLILocator;
pub use file_system::{FileSystem, LocalFileSystem, MemoryFileSystem};
pub use hook_payload::{default_fields, default_session_env, is_valid_session_ref, resume_command, session_id};
pub use hook_targets::{home_dir, AgentHookTarget};
pub use installer::{default_kinds, IntegrationError, IntegrationInstaller, IntegrationMechanism, IntegrationStatus};
pub use offer::{load_offered, mark_offered, pending_offer, OFFERED_INTEGRATIONS_KEY};

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::Arc;

    use serde_json::Value;

    use super::*;

    const ATLAS: &str = r"C:\Users\me\AppData\Local\AtlasTerm\bin\atlas.exe";

    fn env() -> HashMap<String, String> {
        HashMap::from([("USERPROFILE".to_string(), r"C:\Users\me".to_string())])
    }

    fn installer(fs: &Arc<MemoryFileSystem>) -> IntegrationInstaller {
        IntegrationInstaller::new(fs.clone(), env(), ATLAS)
    }

    fn json(fs: &MemoryFileSystem, path: &str) -> Value {
        serde_json::from_slice(&fs.get(path).expect("file")).expect("json")
    }

    #[test]
    fn installs_each_target_and_is_idempotent() {
        let fs = Arc::new(MemoryFileSystem::new());
        let inst = installer(&fs);
        for kind in ["claude", "codex", "antigravity", "copilot"] {
            inst.install(kind).unwrap();
        }
        let claude = json(&fs, r"C:\Users\me\.claude\settings.json");
        let entry = &claude["hooks"]["SessionStart"][0]["hooks"][0];
        assert_eq!(entry["timeout"], 10);
        assert!(entry["command"]
            .as_str()
            .unwrap()
            .starts_with(&format!("\"{ATLAS}\" pane")));
        let copilot = json(&fs, r"C:\Users\me\.copilot\hooks\atlasterm.json");
        assert_eq!(copilot["version"], 1);
        let entry = &copilot["hooks"]["sessionStart"][0];
        assert!(entry["bash"].as_str().unwrap().starts_with('"'));
        assert!(entry["powershell"].as_str().unwrap().starts_with("& \""));
        assert_eq!(entry["timeoutSec"], 10);
        let agy = json(&fs, r"C:\Users\me\.gemini\config\hooks.json");
        assert_eq!(agy["atlasterm"]["PreInvocation"].as_array().unwrap().len(), 1);

        let before = fs.get(r"C:\Users\me\.claude\settings.json");
        inst.install("claude").unwrap();
        assert_eq!(fs.get(r"C:\Users\me\.claude\settings.json"), before);

        for target in AgentHookTarget::all() {
            for key in target.command_keys {
                let cmd = target.command_for_key(key, Path::new(ATLAS));
                for bad in ["/bin/sh", "exec ", "/dev/null", "[ -n", "2>&1", "||"] {
                    assert!(!cmd.contains(bad), "{cmd}");
                }
            }
        }
    }

    #[test]
    fn upgrades_legacy_marker_refreshes_and_backs_up() {
        let fs = Arc::new(MemoryFileSystem::new());
        let path = r"C:\Users\me\.claude\settings.json";
        let backup = format!("{path}.atlasterm-bak");
        fs.insert(
            path,
            r#"{"model":"opus","hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"[ -n \"$ATLASTERM_PANE\" ] || exit 0; exec atlas # atlasterm-integration:claude v1","timeout":10}]},{"hooks":[{"type":"command","command":"echo mine"}]}]}}"#,
        );
        let original = fs.get(path);
        let inst = installer(&fs).with_kinds(vec!["claude".into()]);
        assert_eq!(inst.status()[0].version, Some(1));
        inst.install("claude").unwrap();
        let root = json(&fs, path);
        assert_eq!(root["model"], "opus");
        let groups = root["hooks"]["SessionStart"].as_array().unwrap();
        assert_eq!(groups.len(), 2);
        assert!(groups[0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("--hook-marker atlasterm-integration:claude:v1"));
        assert_eq!(groups[1]["hooks"][0]["command"], "echo mine");
        assert_eq!(fs.get(&backup), original);

        let moved = IntegrationInstaller::new(fs.clone(), env(), r"D:\atlas.exe");
        assert_eq!(moved.refresh_installed().len(), 1);
        assert!(json(&fs, path)["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .starts_with(r#""D:\atlas.exe""#));
        assert!(fs.get(r"C:\Users\me\.codex\hooks.json").is_none());
        assert_eq!(fs.get(&backup), original);

        assert!(moved.uninstall("claude", true).unwrap().starts_with("Restored"));
        assert_eq!(fs.get(path), original);
        assert!(!fs.file_exists(Path::new(&backup)));
    }

    #[test]
    fn uninstall_prunes_and_deletes_only_owned_files() {
        let fs = Arc::new(MemoryFileSystem::new());
        let inst = installer(&fs);
        for kind in ["claude", "antigravity", "copilot"] {
            inst.install(kind).unwrap();
            inst.uninstall(kind, false).unwrap();
        }
        assert_eq!(json(&fs, r"C:\Users\me\.claude\settings.json"), serde_json::json!({}));
        assert!(fs.get(r"C:\Users\me\.gemini\config\hooks.json").is_none());
        assert!(fs.get(r"C:\Users\me\.copilot\hooks\atlasterm.json").is_none());
        assert_eq!(
            inst.uninstall("claude", false).unwrap(),
            "claude integration is not installed"
        );
        assert!(matches!(
            inst.install("aider"),
            Err(IntegrationError::NoIntegration { .. })
        ));

        fs.insert(r"C:\Users\me\.codex\hooks.json", "{not json");
        assert!(matches!(
            inst.install("codex"),
            Err(IntegrationError::InvalidJson { .. })
        ));
        assert_eq!(fs.get(r"C:\Users\me\.codex\hooks.json").unwrap(), b"{not json");
    }

    #[test]
    fn payload_locator_offer_and_cli() {
        let empty = HashMap::new();
        assert_eq!(
            session_id(br#"{"session_id":"abc-123.x:y_z"}"#, "claude", &[], None, &empty).as_deref(),
            Some("abc-123.x:y_z")
        );
        assert_eq!(session_id(br#"{"session_id":"bad id!"}"#, "claude", &[], None, &empty), None);
        assert_eq!(
            resume_command("antigravity", "x1").unwrap(),
            ["agy", "--conversation", "x1"]
        );

        let fs = Arc::new(MemoryFileSystem::new());
        fs.insert(r"C:\tools\claude.cmd", "");
        let mut env = env();
        env.insert("PATH".into(), r#"C:\nope;;"C:\tools\""#.into());
        env.insert("PATHEXT".into(), ".COM;.EXE;.CMD".into());
        let locator = AgentCLILocator::new(fs.clone(), env.clone());
        assert_eq!(locator.path("claude").unwrap(), Path::new(r"C:\tools\claude.cmd"));
        assert_eq!(locator.path("codex"), None);

        let inst = IntegrationInstaller::new(fs.clone(), env, ATLAS);
        assert_eq!(pending_offer(&inst.status(), &[]).len(), 1);
        let config = Path::new(r"C:\Users\me\AppData\Local\AtlasTerm\config.json");
        fs.insert(config, r#"{"theme":"dark","offered_integrations":["codex"]}"#);
        mark_offered(&*fs, config, &["claude".into(), "codex".into()]).unwrap();
        assert_eq!(load_offered(&*fs, config), ["codex", "claude"]);
        assert_eq!(json(&fs, config.to_str().unwrap())["theme"], "dark");

        let args = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        assert_eq!(IntegrationCli::run(&args("install --detected"), &inst, None, false).1, 2);
        assert_eq!(IntegrationCli::run(&args("install"), &inst, None, false).1, 2);
        let (out, code) = IntegrationCli::run(&args("install aider"), &inst, None, false);
        assert!(out.contains("no integration for aider"));
        assert_eq!(code, 1);
        let (out, code) = IntegrationCli::run(&args("install --detected --yes"), &inst, None, true);
        assert_eq!(code, 0);
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()[0]["ok"], true);
        let (out, _) = IntegrationCli::run(&args("status"), &inst, None, false);
        let claude_row = out.lines().find(|l| l.starts_with("claude")).unwrap();
        assert!(claude_row.contains("installed v1"), "{out}");
    }
}
