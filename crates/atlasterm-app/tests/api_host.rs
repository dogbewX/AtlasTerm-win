//! Acceptance tests for `atlasterm_app_lib::api_host` (spec criterion 1).
//!
//! Contract assumed from the spec ("a pure helper that builds the env map"):
//!
//! ```text
//! pub fn pane_spawn_env(sessions: &SessionManager, pane_id: &str) -> BTreeMap<String, String>
//! ```
//!
//! The helper looks up the pane's public ID from `SessionManager::snapshot()` and returns the
//! entries that must be merged into `PaneSpawnRequest.env` (`ATLASTERM_PANE`, `ATLASTERM_SOCKET`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use atlasterm_app_lib::api_host::pane_spawn_env;
use atlasterm_app_lib::session_manager::SessionManager;
use atlasterm_core::git::NoopGitProbe;
use atlasterm_core::session::Axis;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("atlasterm-api-host-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn manager(dir: &TempDir) -> SessionManager {
    SessionManager::in_dir(
        dir.0.clone(),
        r"C:\Workspace".to_string(),
        Arc::new(NoopGitProbe),
        Vec::new(),
    )
}

/// Hand-rolled `^w\d+:p\d+$` (the app crate has no regex dependency).
fn is_pane_public_id(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('w') else {
        return false;
    };
    let Some((w, p)) = rest.split_once(':') else {
        return false;
    };
    let Some(p) = p.strip_prefix('p') else {
        return false;
    };
    !w.is_empty()
        && !p.is_empty()
        && w.bytes().all(|b| b.is_ascii_digit())
        && p.bytes().all(|b| b.is_ascii_digit())
}

fn first_pane_id(sm: &SessionManager) -> String {
    let snap = sm.snapshot();
    snap.session.workspaces[0].tabs[0]
        .layout
        .first_pane()
        .expect("fresh session has a pane")
        .id
        .clone()
}

#[test]
fn api_host_pane_spawn_env_has_public_pane_id_and_socket() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    let pane = first_pane_id(&sm);

    let env: BTreeMap<String, String> = pane_spawn_env(&sm, &pane);

    let public = env.get("ATLASTERM_PANE").expect("ATLASTERM_PANE is set");
    assert!(
        is_pane_public_id(public),
        "ATLASTERM_PANE must match ^w\\d+:p\\d+$, got {public:?}"
    );
    assert_ne!(public, &pane, "must not fall back to the internal UUID");

    let socket = env.get("ATLASTERM_SOCKET").expect("ATLASTERM_SOCKET is set");
    assert_eq!(socket, &atlasterm_win::default_pipe_path());
}

#[test]
fn api_host_pane_spawn_env_fresh_session_first_pane_is_w1_p1() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    let pane = first_pane_id(&sm);
    let env = pane_spawn_env(&sm, &pane);
    assert_eq!(env.get("ATLASTERM_PANE").map(String::as_str), Some("w1:p1"));
}

#[test]
fn api_host_pane_spawn_env_matches_snapshot_public_id_after_split() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    let first = first_pane_id(&sm);

    let payload = sm.mutate(|m| m.split_pane(&first, Axis::Horizontal, Default::default()));
    let second = payload.created_id.clone().expect("split creates a pane");
    assert_ne!(first, second);

    let snap = sm.snapshot();
    for pane in [&first, &second] {
        let expected = snap
            .session
            .public_id_of_pane(pane)
            .expect("pane has a public id");
        let env = pane_spawn_env(&sm, pane);
        assert_eq!(env.get("ATLASTERM_PANE"), Some(&expected));
        assert!(is_pane_public_id(&expected));
    }
    assert_eq!(
        pane_spawn_env(&sm, &second).get("ATLASTERM_PANE").map(String::as_str),
        Some("w1:p2")
    );
    assert_ne!(
        pane_spawn_env(&sm, &first).get("ATLASTERM_PANE"),
        pane_spawn_env(&sm, &second).get("ATLASTERM_PANE")
    );
}

#[test]
fn api_host_pane_spawn_env_falls_back_to_internal_uuid_for_unknown_pane() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    let unknown = uuid::Uuid::new_v4().to_string();

    let env = pane_spawn_env(&sm, &unknown);

    assert_eq!(env.get("ATLASTERM_PANE"), Some(&unknown));
    assert_eq!(
        env.get("ATLASTERM_SOCKET"),
        Some(&atlasterm_win::default_pipe_path())
    );
}

#[test]
fn api_host_pane_spawn_env_only_sets_atlasterm_keys() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    let pane = first_pane_id(&sm);
    let env = pane_spawn_env(&sm, &pane);
    for key in env.keys() {
        assert!(
            key.starts_with("ATLASTERM_"),
            "helper must not touch unrelated env keys, got {key}"
        );
    }
}
