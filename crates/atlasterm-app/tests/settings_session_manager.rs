//! Spec 04 (app-host) acceptance criterion 1: `SessionManager` first-launch folder,
//! fresh-start detection and default-shell selection.

use std::path::PathBuf;
use std::sync::Arc;

use atlasterm_app_lib::session_manager::SessionManager;
use atlasterm_core::git::NoopGitProbe;
use atlasterm_core::terminal::{ShellKind, ShellProfile};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir =
            std::env::temp_dir().join(format!("atlasterm-settings-sm-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn shells() -> Vec<ShellProfile> {
    vec![
        ShellProfile {
            id: "pwsh".to_string(),
            name: "PowerShell 7".to_string(),
            kind: ShellKind::PowerShell7,
            executable: "pwsh.exe".to_string(),
            args: vec!["-NoLogo".to_string()],
            is_default: true,
        },
        ShellProfile {
            id: "git-bash".to_string(),
            name: "Git Bash".to_string(),
            kind: ShellKind::GitBash,
            executable: r"C:\Program Files\Git\bin\bash.exe".to_string(),
            args: vec!["--login".to_string(), "-i".to_string()],
            is_default: false,
        },
    ]
}

fn manager(dir: &TempDir) -> SessionManager {
    SessionManager::in_dir(
        dir.0.clone(),
        r"C:\Workspace".to_string(),
        Arc::new(NoopGitProbe),
        shells(),
    )
}

fn eq_path(a: &str, b: &str) -> bool {
    a.replace('/', "\\")
        .trim_end_matches('\\')
        .eq_ignore_ascii_case(b.replace('/', "\\").trim_end_matches('\\'))
}

// ---- started_fresh ----

#[test]
fn started_fresh_is_true_without_session_json() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    assert!(sm.started_fresh(), "no session.json -> fresh");
}

#[test]
fn started_fresh_is_false_after_flush_and_reload() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    assert!(sm.started_fresh());
    sm.flush();
    drop(sm);

    let reloaded = manager(&dir);
    assert!(
        !reloaded.started_fresh(),
        "a restored session.json must not count as fresh"
    );
}

// ---- apply_first_launch_folder ----

#[test]
fn apply_first_launch_folder_updates_section_root_pane_cwd_and_session_default() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    assert!(sm.started_fresh());

    let _payload = sm.apply_first_launch_folder("C:\\Chosen".into());

    let session = sm.snapshot().session;
    let ws = &session.workspaces[0];
    assert!(eq_path(&ws.root, r"C:\Chosen"), "section root was {}", ws.root);
    let pane = ws.tabs[0].layout.first_pane().expect("starter pane");
    assert!(eq_path(&pane.cwd, r"C:\Chosen"), "starter pane cwd was {}", pane.cwd);
    let default_folder = session.default_folder.as_deref().expect("session default folder");
    assert!(
        eq_path(default_folder, r"C:\Chosen"),
        "session.default_folder was {default_folder}"
    );
}

#[test]
fn apply_first_launch_folder_does_not_touch_a_restored_session() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    sm.flush();
    drop(sm);

    let restored = manager(&dir);
    assert!(!restored.started_fresh());
    let _ = restored.apply_first_launch_folder("C:\\Chosen".into());

    let session = restored.snapshot().session;
    let ws = &session.workspaces[0];
    assert!(eq_path(&ws.root, r"C:\Workspace"), "root changed to {}", ws.root);
    let pane = ws.tabs[0].layout.first_pane().expect("pane");
    assert!(eq_path(&pane.cwd, r"C:\Workspace"), "cwd changed to {}", pane.cwd);
}

// ---- set_default_folder ----

#[test]
fn set_default_folder_sets_session_default_even_for_restored_session() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    sm.flush();
    drop(sm);

    let restored = manager(&dir);
    let _ = restored.set_default_folder("D:/Projects".into());
    let session = restored.snapshot().session;
    let folder = session.default_folder.as_deref().expect("default folder set");
    assert!(eq_path(folder, r"D:\Projects"), "default_folder was {folder}");
}

// ---- set_default_shell_id ----

#[test]
fn set_default_shell_id_git_bash_is_picked_by_resolve_shell_spec() {
    let dir = TempDir::new();
    let sm = manager(&dir);

    let _ = sm.set_default_shell_id(Some("git-bash".into()));

    let spec = sm.resolve_shell_spec(None, None);
    assert_eq!(spec.label.as_deref(), Some("Git Bash"));
    assert_eq!(
        spec.shell.as_deref(),
        Some(r"C:\Program Files\Git\bin\bash.exe")
    );

    let shells = sm.available_shells();
    let defaults: Vec<&str> = shells
        .iter()
        .filter(|s| s.is_default)
        .map(|s| s.id.as_str())
        .collect();
    assert_eq!(defaults, vec!["git-bash"], "exactly one is_default");
}

#[test]
fn set_default_shell_id_none_or_unknown_keeps_discovery_order() {
    let dir = TempDir::new();
    let sm = manager(&dir);

    let _ = sm.set_default_shell_id(Some("git-bash".into()));
    let _ = sm.set_default_shell_id(None);
    assert_eq!(sm.resolve_shell_spec(None, None).label.as_deref(), Some("PowerShell 7"));
    let defaults: Vec<String> = sm
        .available_shells()
        .into_iter()
        .filter(|s| s.is_default)
        .map(|s| s.id)
        .collect();
    assert_eq!(defaults, vec!["pwsh".to_string()]);

    let _ = sm.set_default_shell_id(Some("no-such-shell".into()));
    assert_eq!(sm.resolve_shell_spec(None, None).label.as_deref(), Some("PowerShell 7"));
    assert_eq!(
        sm.available_shells().iter().filter(|s| s.is_default).count(),
        1
    );
}

#[test]
fn explicit_shell_id_still_wins_over_default_shell_id() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    let _ = sm.set_default_shell_id(Some("git-bash".into()));
    let spec = sm.resolve_shell_spec(Some("pwsh"), None);
    assert_eq!(spec.label.as_deref(), Some("PowerShell 7"));
}
