//! Process-level tests for `atlas integration status|install|uninstall`.
//!
//! Every test runs the real `atlas` binary with `USERPROFILE`, `LOCALAPPDATA` and `APPDATA` pointed
//! at a unique dir under `std::env::temp_dir()`, `PATH` pointed at an empty (or seeded) dir, and the
//! agent config env vars removed, so nothing on the developer machine is read or written.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Env {
    root: PathBuf,
    path_dir: PathBuf,
    pipe: String,
    extra: Vec<(String, String)>,
}

impl Env {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let tag = format!("{}-{nanos}-{n}", std::process::id());
        let root = std::env::temp_dir().join(format!("atlas-integration-cli-{tag}"));
        let path_dir = root.join("pathbin");
        std::fs::create_dir_all(&path_dir).expect("create temp PATH dir");
        Self {
            root,
            path_dir,
            pipe: format!(r"\\.\pipe\atlasterm-test-absent-{tag}"),
            extra: Vec::new(),
        }
    }

    fn with_env(mut self, key: &str, value: &str) -> Self {
        self.extra.push((key.to_string(), value.to_string()));
        self
    }

    /// Puts a fake agent CLI (`<name>.cmd`) on the test `PATH`.
    fn fake_cli(&self, name: &str) -> PathBuf {
        let p = self.path_dir.join(format!("{name}.cmd"));
        std::fs::write(&p, "@echo off\r\n").expect("write fake cli");
        p
    }

    fn claude_settings(&self) -> PathBuf {
        self.root.join(".claude").join("settings.json")
    }

    fn codex_hooks(&self) -> PathBuf {
        self.root.join(".codex").join("hooks.json")
    }

    fn copilot_hooks(&self) -> PathBuf {
        self.root
            .join(".copilot")
            .join("hooks")
            .join("atlasterm.json")
    }

    fn antigravity_hooks(&self) -> PathBuf {
        self.root.join(".gemini").join("config").join("hooks.json")
    }

    fn installed_atlas(&self) -> PathBuf {
        self.root.join("AtlasTerm").join("bin").join("atlas.exe")
    }

    fn atlas(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_atlas"));
        cmd.args(args)
            .env("USERPROFILE", &self.root)
            .env("LOCALAPPDATA", &self.root)
            .env("APPDATA", self.root.join("Roaming"))
            .env("PATH", &self.path_dir)
            .env("ATLASTERM_SOCKET", &self.pipe)
            .env_remove("ATLASTERM_PANE")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .env_remove("COPILOT_HOME")
            .env_remove("HOMEDRIVE")
            .env_remove("HOMEPATH");
        for (k, v) in &self.extra {
            cmd.env(k, v);
        }
        cmd.output().expect("run atlas binary")
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn read_json(path: &Path) -> Value {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("{} is not JSON ({e}): {text}", path.display()))
}

fn norm(s: &str) -> String {
    s.replace('/', "\\").to_lowercase()
}

/// Every `command` string under `hooks.SessionStart[*].hooks[*]`.
fn grouped_commands(root: &Value) -> Vec<String> {
    root["hooks"]["SessionStart"]
        .as_array()
        .map(|groups| {
            groups
                .iter()
                .flat_map(|g| g["hooks"].as_array().cloned().unwrap_or_default())
                .filter_map(|e| e["command"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn marked(commands: &[String], kind: &str) -> usize {
    let marker = format!("--hook-marker atlasterm-integration:{kind}:v1");
    commands.iter().filter(|c| c.contains(&marker)).count()
}

fn status_json(env: &Env) -> Vec<Value> {
    let out = env.atlas(&["integration", "status", "--json"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let value: Value = serde_json::from_str(&stdout(&out))
        .unwrap_or_else(|e| panic!("status --json is not JSON ({e}): {}", stdout(&out)));
    value
        .as_array()
        .cloned()
        .expect("status --json is an array")
}

fn status_of<'a>(statuses: &'a [Value], kind: &str) -> &'a Value {
    statuses
        .iter()
        .find(|s| s["kind"] == kind)
        .unwrap_or_else(|| panic!("no status for {kind}: {statuses:?}"))
}

fn assert_no_sh_syntax(cmd: &str) {
    for bad in ["[ -n", "exec ", "/dev/null", "||", "2>&1", "/bin/sh"] {
        assert!(
            !cmd.contains(bad),
            "hook command must not contain {bad:?}: {cmd}"
        );
    }
}

// ---------------------------------------------------------------------------
// Acceptance criterion 2
// ---------------------------------------------------------------------------

#[test]
fn status_json_lists_the_four_hook_kinds() {
    let env = Env::new();
    let statuses = status_json(&env);
    for kind in ["claude", "codex", "antigravity", "copilot"] {
        let s = status_of(&statuses, kind);
        assert_eq!(s["mechanism"], "hook", "status: {s}");
        assert_eq!(s["installed"], false, "status: {s}");
        assert!(s.get("configPath").is_some(), "camelCase configPath: {s}");
        assert!(s.get("cliPath").is_some(), "camelCase cliPath: {s}");
    }
}

#[test]
fn status_json_reports_config_paths_under_userprofile() {
    let env = Env::new();
    let statuses = status_json(&env);
    let expect = [
        ("claude", env.claude_settings()),
        ("codex", env.codex_hooks()),
        ("antigravity", env.antigravity_hooks()),
        ("copilot", env.copilot_hooks()),
    ];
    for (kind, path) in expect {
        let got = status_of(&statuses, kind)["configPath"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert_eq!(norm(&got), norm(&path.display().to_string()), "{kind}");
    }
}

#[test]
fn status_json_marks_other_manifests_as_none() {
    let env = Env::new();
    let statuses = status_json(&env);
    assert!(
        statuses.len() > 4,
        "every bundled manifest is listed: {statuses:?}"
    );
    for s in &statuses {
        let kind = s["kind"].as_str().unwrap();
        let mech = s["mechanism"].as_str().unwrap();
        if ["claude", "codex", "antigravity", "copilot"].contains(&kind) {
            assert_eq!(mech, "hook");
        } else {
            assert_eq!(mech, "none", "{kind} has no hook target");
        }
    }
    let kinds: Vec<&str> = statuses.iter().filter_map(|s| s["kind"].as_str()).collect();
    let pos = |k: &str| kinds.iter().position(|x| *x == k).unwrap();
    assert!(
        pos("antigravity") < pos("claude")
            && pos("claude") < pos("codex")
            && pos("codex") < pos("copilot"),
        "statuses follow manifest order: {kinds:?}"
    );
}

#[test]
fn install_claude_writes_settings_and_copies_atlas() {
    let env = Env::new();
    let out = env.atlas(&["integration", "install", "claude"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout: {} stderr: {}",
        stdout(&out),
        stderr(&out)
    );
    assert!(
        stdout(&out).contains("Installed claude integration v1 in"),
        "stdout: {}",
        stdout(&out)
    );

    let settings = env.claude_settings();
    assert!(settings.is_file(), "{} must exist", settings.display());
    let commands = grouped_commands(&read_json(&settings));
    assert_eq!(commands.len(), 1, "commands: {commands:?}");
    let cmd = &commands[0];
    let atlas = env.installed_atlas().display().to_string();
    assert!(
        norm(cmd).contains(&norm(&atlas)),
        "command {cmd} must point at {atlas}"
    );
    assert!(
        cmd.contains("--hook-marker atlasterm-integration:claude:v1"),
        "command: {cmd}"
    );
    assert!(
        cmd.contains("pane report-agent-session --agent claude --stdin-json"),
        "command: {cmd}"
    );
    assert!(
        cmd.starts_with('"'),
        "cmd/bash form starts with a quoted path: {cmd}"
    );
    assert_no_sh_syntax(cmd);

    let installed = env.installed_atlas();
    assert!(installed.is_file(), "{} must exist", installed.display());
    let original = std::fs::read(env!("CARGO_BIN_EXE_atlas")).expect("read built atlas");
    let copied = std::fs::read(&installed).expect("read copied atlas");
    assert!(
        original == copied,
        "installed atlas.exe must be a copy of the running binary"
    );
}

#[test]
fn install_claude_entry_shape_and_timeout() {
    let env = Env::new();
    let out = env.atlas(&["integration", "install", "claude"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let root = read_json(&env.claude_settings());
    let entry = &root["hooks"]["SessionStart"][0]["hooks"][0];
    assert_eq!(entry["type"], "command", "entry: {entry}");
    assert_eq!(entry["timeout"], 10, "entry: {entry}");
    let text = std::fs::read_to_string(env.claude_settings()).unwrap();
    assert!(
        text.ends_with('\n'),
        "pretty-printed with a trailing newline"
    );
}

#[test]
fn uninstall_claude_exits_zero_and_removes_the_hook() {
    let env = Env::new();
    let inst = env.atlas(&["integration", "install", "claude"]);
    assert_eq!(inst.status.code(), Some(0), "stderr: {}", stderr(&inst));

    let out = env.atlas(&["integration", "uninstall", "claude"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout: {} stderr: {}",
        stdout(&out),
        stderr(&out)
    );
    assert!(
        stdout(&out).contains("Removed claude integration from"),
        "stdout: {}",
        stdout(&out)
    );
    if env.claude_settings().exists() {
        let text = std::fs::read_to_string(env.claude_settings()).unwrap();
        assert!(
            !text.contains("atlasterm-integration:claude"),
            "settings: {text}"
        );
    }
    assert!(
        env.installed_atlas().is_file(),
        "uninstall leaves atlas.exe in place"
    );
}

#[test]
fn install_without_kind_is_usage_error() {
    let env = Env::new();
    let out = env.atlas(&["integration", "install"]);
    assert_eq!(
        out.status.code(),
        Some(2),
        "stdout: {} stderr: {}",
        stdout(&out),
        stderr(&out)
    );
    assert!(!env.claude_settings().exists());
}

// ---------------------------------------------------------------------------
// More install / uninstall behaviour
// ---------------------------------------------------------------------------

#[test]
fn uninstall_without_kind_is_usage_error() {
    let env = Env::new();
    let out = env.atlas(&["integration", "uninstall"]);
    assert_eq!(out.status.code(), Some(2), "stderr: {}", stderr(&out));
}

#[test]
fn unknown_integration_subcommand_is_usage_error() {
    let env = Env::new();
    let out = env.atlas(&["integration", "frobnicate"]);
    assert_eq!(out.status.code(), Some(2), "stderr: {}", stderr(&out));
}

#[test]
fn install_unknown_kind_fails_with_no_integration() {
    let env = Env::new();
    let out = env.atlas(&["integration", "install", "no-such-agent"]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout: {} stderr: {}",
        stdout(&out),
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("no integration for no-such-agent"),
        "errors go to stderr: {}",
        stderr(&out)
    );
}

#[test]
fn uninstall_when_not_installed_says_so() {
    let env = Env::new();
    let out = env.atlas(&["integration", "uninstall", "claude"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).contains("claude integration is not installed"),
        "stdout: {}",
        stdout(&out)
    );
}

#[test]
fn install_twice_keeps_one_marked_entry() {
    let env = Env::new();
    for _ in 0..2 {
        let out = env.atlas(&["integration", "install", "claude"]);
        assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    }
    let commands = grouped_commands(&read_json(&env.claude_settings()));
    assert_eq!(marked(&commands, "claude"), 1, "commands: {commands:?}");
}

#[test]
fn install_preserves_user_settings_and_writes_one_backup() {
    let env = Env::new();
    let settings = env.claude_settings();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let original = r#"{
  "model": "opus",
  "hooks": {
    "SessionStart": [ { "hooks": [ { "type": "command", "command": "echo mine" } ] } ],
    "Stop": [ { "hooks": [ { "type": "command", "command": "echo stop" } ] } ]
  }
}
"#;
    std::fs::write(&settings, original).unwrap();

    let out = env.atlas(&["integration", "install", "claude"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));

    let root = read_json(&settings);
    assert_eq!(root["model"], "opus");
    assert_eq!(root["hooks"]["Stop"][0]["hooks"][0]["command"], "echo stop");
    let commands = grouped_commands(&root);
    assert!(
        commands.iter().any(|c| c == "echo mine"),
        "commands: {commands:?}"
    );
    assert_eq!(marked(&commands, "claude"), 1, "commands: {commands:?}");

    let backup = PathBuf::from(format!("{}.atlasterm-bak", settings.display()));
    assert!(backup.is_file(), "first edit backs up the original");
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);

    // A second install must not overwrite the original backup.
    let again = env.atlas(&["integration", "install", "claude"]);
    assert_eq!(again.status.code(), Some(0), "stderr: {}", stderr(&again));
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);
}

#[test]
fn install_refuses_invalid_json_and_leaves_file_untouched() {
    let env = Env::new();
    let settings = env.claude_settings();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let broken = "{ \"model\": \"opus\", ";
    std::fs::write(&settings, broken).unwrap();

    let out = env.atlas(&["integration", "install", "claude"]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout: {} stderr: {}",
        stdout(&out),
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("is not valid JSON; left unchanged"),
        "stderr: {}",
        stderr(&out)
    );
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), broken);
}

#[test]
fn install_json_prints_ok_object() {
    let env = Env::new();
    let out = env.atlas(&["integration", "install", "claude", "--json"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let v: Value = serde_json::from_str(&stdout(&out))
        .unwrap_or_else(|e| panic!("install --json is not JSON ({e}): {}", stdout(&out)));
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["kind"], "claude", "{v}");
    assert!(
        v["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Installed claude integration v1"),
        "{v}"
    );
    assert_eq!(
        norm(v["configPath"].as_str().unwrap_or_default()),
        norm(&env.claude_settings().display().to_string())
    );
}

#[test]
fn install_json_error_goes_to_stderr_and_exits_one() {
    let env = Env::new();
    let settings = env.claude_settings();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, "not json").unwrap();

    let out = env.atlas(&["integration", "install", "claude", "--json"]);
    assert_eq!(out.status.code(), Some(1), "stdout: {}", stdout(&out));
    let v: Value = serde_json::from_str(stderr(&out).trim())
        .unwrap_or_else(|e| panic!("error JSON on stderr ({e}): {}", stderr(&out)));
    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(v["kind"], "claude", "{v}");
    assert!(
        v["error"]
            .as_str()
            .unwrap_or_default()
            .contains("not valid JSON"),
        "{v}"
    );
}

#[test]
fn install_codex_prints_trust_note() {
    let env = Env::new();
    let out = env.atlas(&["integration", "install", "codex"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).contains("Codex will ask you to trust this hook the next time it starts."),
        "stdout: {}",
        stdout(&out)
    );
    let commands = grouped_commands(&read_json(&env.codex_hooks()));
    assert_eq!(marked(&commands, "codex"), 1, "commands: {commands:?}");
}

#[test]
fn install_copilot_writes_bash_and_powershell_forms() {
    let env = Env::new();
    let out = env.atlas(&["integration", "install", "copilot"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let root = read_json(&env.copilot_hooks());
    assert_eq!(root["version"], 1, "root defaults: {root}");
    let entry = &root["hooks"]["sessionStart"][0];
    assert_eq!(entry["timeoutSec"], 10, "entry: {entry}");
    let bash = entry["bash"].as_str().expect("bash key");
    let ps = entry["powershell"].as_str().expect("powershell key");
    assert!(bash.starts_with('"'), "bash: {bash}");
    assert!(ps.starts_with("& \""), "powershell: {ps}");
    assert_eq!(&ps[2..], bash, "powershell is `& ` + the bash form");
    assert!(bash.contains("--hook-marker atlasterm-integration:copilot:v1"));
    assert_no_sh_syntax(bash);
    assert_no_sh_syntax(ps);
}

#[test]
fn uninstall_copilot_deletes_the_file() {
    let env = Env::new();
    assert_eq!(
        env.atlas(&["integration", "install", "copilot"])
            .status
            .code(),
        Some(0)
    );
    assert!(env.copilot_hooks().is_file());
    let out = env.atlas(&["integration", "uninstall", "copilot"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        !env.copilot_hooks().exists(),
        "copilot file removed when only defaults remain"
    );
}

#[test]
fn install_antigravity_writes_ungrouped_entry() {
    let env = Env::new();
    let out = env.atlas(&["integration", "install", "antigravity"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let root = read_json(&env.antigravity_hooks());
    let entry = &root["atlasterm"]["PreInvocation"][0];
    let cmd = entry["command"].as_str().expect("command key");
    assert!(
        cmd.contains("--agent antigravity --stdin-json"),
        "cmd: {cmd}"
    );
    assert!(cmd.contains("--hook-marker atlasterm-integration:antigravity:v1"));
}

#[test]
fn claude_config_dir_overrides_the_settings_path() {
    let env = Env::new();
    let custom = env.root.join("custom-claude");
    let env = env.with_env("CLAUDE_CONFIG_DIR", &custom.display().to_string());
    let out = env.atlas(&["integration", "install", "claude"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(custom.join("settings.json").is_file());
    assert!(!env.claude_settings().exists());
}

#[test]
fn status_after_install_shows_installed_v1() {
    let env = Env::new();
    assert_eq!(
        env.atlas(&["integration", "install", "claude"])
            .status
            .code(),
        Some(0)
    );
    let statuses = status_json(&env);
    let s = status_of(&statuses, "claude");
    assert_eq!(s["installed"], true, "{s}");
    assert_eq!(s["version"], 1, "{s}");
    assert_eq!(status_of(&statuses, "codex")["installed"], false);
}

#[test]
fn status_plain_output_is_a_table() {
    let env = Env::new();
    assert_eq!(
        env.atlas(&["integration", "install", "claude"])
            .status
            .code(),
        Some(0)
    );
    let out = env.atlas(&["integration", "status"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(
        !text.trim_start().starts_with('['),
        "plain status is not JSON: {text}"
    );
    let claude_line = text
        .lines()
        .find(|l| l.trim_start().starts_with("claude"))
        .unwrap_or_else(|| panic!("no claude row: {text}"));
    assert!(claude_line.contains("hook"), "row: {claude_line}");
    assert!(claude_line.contains("installed v1"), "row: {claude_line}");
    assert!(
        claude_line.contains("not found"),
        "no claude CLI on the test PATH: {claude_line}"
    );
    let codex_line = text
        .lines()
        .find(|l| l.trim_start().starts_with("codex"))
        .unwrap_or_else(|| panic!("no codex row: {text}"));
    assert!(codex_line.contains("not installed"), "row: {codex_line}");
}

#[test]
fn uninstall_restore_backup_puts_the_original_back() {
    let env = Env::new();
    let settings = env.claude_settings();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let original = "{\n  \"model\": \"opus\"\n}\n";
    std::fs::write(&settings, original).unwrap();
    assert_eq!(
        env.atlas(&["integration", "install", "claude"])
            .status
            .code(),
        Some(0)
    );

    let out = env.atlas(&["integration", "uninstall", "claude", "--restore-backup"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).contains("Restored "),
        "stdout: {}",
        stdout(&out)
    );
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), original);
    let backup = PathBuf::from(format!("{}.atlasterm-bak", settings.display()));
    assert!(!backup.exists(), "backup is deleted after restore");
}

#[test]
fn uninstall_restore_backup_without_backup_fails() {
    let env = Env::new();
    let out = env.atlas(&["integration", "uninstall", "claude", "--restore-backup"]);
    assert_eq!(out.status.code(), Some(1), "stdout: {}", stdout(&out));
    assert!(
        stderr(&out).contains("no backup at"),
        "stderr: {}",
        stderr(&out)
    );
}

// ---------------------------------------------------------------------------
// install --detected
// ---------------------------------------------------------------------------

#[test]
fn detected_with_no_clis_installs_nothing() {
    let env = Env::new();
    let out = env.atlas(&["integration", "install", "--detected", "--yes"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        stdout(&out).contains("No agent CLIs found; nothing to install"),
        "stdout: {}",
        stdout(&out)
    );
    assert!(!env.claude_settings().exists());
}

#[test]
fn detected_without_yes_and_no_terminal_exits_two() {
    let env = Env::new();
    env.fake_cli("claude");
    let out = env.atlas(&["integration", "install", "--detected"]);
    assert_eq!(
        out.status.code(),
        Some(2),
        "stdout: {} stderr: {}",
        stdout(&out),
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("pass --yes to install without asking"),
        "stderr: {}",
        stderr(&out)
    );
    assert!(
        !env.claude_settings().exists(),
        "nothing installed without consent"
    );
}

#[test]
fn detected_yes_installs_only_found_clis() {
    let env = Env::new();
    let cli = env.fake_cli("claude");
    let statuses = status_json(&env);
    let found = status_of(&statuses, "claude")["cliPath"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(
        norm(&found),
        norm(&cli.display().to_string()),
        "locator finds claude.cmd on PATH"
    );

    let out = env.atlas(&["integration", "install", "--detected", "--yes"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout: {} stderr: {}",
        stdout(&out),
        stderr(&out)
    );
    assert!(env.claude_settings().is_file());
    assert!(!env.codex_hooks().exists());
    assert!(!env.copilot_hooks().exists());
    assert!(!env.antigravity_hooks().exists());
    assert!(env.installed_atlas().is_file());
}

#[test]
fn detected_finds_clis_in_appdata_npm() {
    let env = Env::new();
    let npm_dir = env.root.join("Roaming").join("npm");
    std::fs::create_dir_all(&npm_dir).unwrap();
    std::fs::write(npm_dir.join("codex.cmd"), "@echo off\r\n").unwrap();
    let out = env.atlas(&["integration", "install", "--detected", "--yes"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(
        env.codex_hooks().is_file(),
        "codex found via %APPDATA%\\npm"
    );
    assert!(!env.claude_settings().exists());
}

#[test]
fn detected_json_prints_an_array_of_results() {
    let env = Env::new();
    env.fake_cli("claude");
    env.fake_cli("copilot");
    let out = env.atlas(&["integration", "install", "--detected", "--yes", "--json"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    let v: Value = serde_json::from_str(&stdout(&out))
        .unwrap_or_else(|e| panic!("--detected --json is not JSON ({e}): {}", stdout(&out)));
    let arr = v.as_array().expect("array");
    let kinds: Vec<&str> = arr.iter().filter_map(|o| o["kind"].as_str()).collect();
    assert_eq!(kinds, vec!["claude", "copilot"], "{v}");
    assert!(arr.iter().all(|o| o["ok"] == true), "{v}");
}

#[test]
fn detected_one_failure_does_not_stop_the_others() {
    let env = Env::new();
    env.fake_cli("claude");
    env.fake_cli("codex");
    let settings = env.claude_settings();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, "{ broken").unwrap();

    let out = env.atlas(&["integration", "install", "--detected", "--yes"]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout: {} stderr: {}",
        stdout(&out),
        stderr(&out)
    );
    assert!(
        env.codex_hooks().is_file(),
        "codex still installed after claude failed"
    );
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), "{ broken");
}

// ---------------------------------------------------------------------------
// Offline behaviour, help and the installed hook binary
// ---------------------------------------------------------------------------

#[test]
fn integration_works_with_atlasterm_not_running() {
    // ATLASTERM_SOCKET points at a pipe that does not exist; integration must not need it.
    let env = Env::new();
    let out = env.atlas(&["integration", "status"]);
    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(!stderr(&out).contains("AtlasTerm is not running"));
}

#[test]
fn help_lists_integration_commands() {
    let env = Env::new();
    let out = env.atlas(&["--help"]);
    assert_eq!(out.status.code(), Some(0));
    let text = format!("{}{}", stdout(&out), stderr(&out));
    assert!(text.contains("integration"), "help: {text}");
    for sub in ["status", "install", "uninstall"] {
        assert!(text.contains(sub), "help mentions {sub}: {text}");
    }
}

#[test]
fn installed_hook_binary_runs_silently_outside_atlasterm() {
    let env = Env::new();
    assert_eq!(
        env.atlas(&["integration", "install", "claude"])
            .status
            .code(),
        Some(0)
    );
    let out = Command::new(env.installed_atlas())
        .args([
            "pane",
            "report-agent-session",
            "--agent",
            "claude",
            "--stdin-json",
            "--hook-marker",
            "atlasterm-integration:claude:v1",
        ])
        .env("LOCALAPPDATA", &env.root)
        .env("ATLASTERM_SOCKET", &env.pipe)
        .env_remove("ATLASTERM_PANE")
        .output()
        .expect("run installed atlas.exe");
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty(), "stdout: {}", stdout(&out));
    assert!(out.stderr.is_empty(), "stderr: {}", stderr(&out));
}
