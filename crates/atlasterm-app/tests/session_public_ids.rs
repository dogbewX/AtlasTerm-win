//! `SessionManager` keeps public IDs stable through RPC/UI mutations and autosave.
//! These only use existing public APIs, so they guard the state the `ApiHost` reads (spec A/E).

use std::path::PathBuf;
use std::sync::Arc;

use atlasterm_app_lib::session_manager::SessionManager;
use atlasterm_core::git::NoopGitProbe;
use atlasterm_core::session::{Axis, SessionStore};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("atlasterm-pubid-{}", uuid::Uuid::new_v4()));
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

fn first_pane_id(sm: &SessionManager) -> String {
    sm.snapshot().session.workspaces[0].tabs[0]
        .layout
        .first_pane()
        .expect("pane")
        .id
        .clone()
}

#[test]
fn fresh_session_manager_assigns_w1_t1_p1() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    let snap = sm.snapshot();
    let ws = &snap.session.workspaces[0];
    let tab = &ws.tabs[0];
    let pane = tab.layout.first_pane().expect("pane");
    assert_eq!(snap.session.public_id_of_workspace(&ws.id).as_deref(), Some("w1"));
    assert_eq!(snap.session.public_id_of_tab(&tab.id).as_deref(), Some("w1:t1"));
    assert_eq!(snap.session.public_id_of_pane(&pane.id).as_deref(), Some("w1:p1"));
}

#[test]
fn split_through_manager_mutate_gets_next_pane_number_and_resolves_both_ways() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    let first = first_pane_id(&sm);

    let payload = sm.mutate(|m| m.split_pane(&first, Axis::Horizontal, Default::default()));
    let second = payload.created_id.expect("created pane id");

    let session = sm.snapshot().session;
    assert_eq!(session.public_id_of_pane(&second).as_deref(), Some("w1:p2"));
    assert_eq!(session.pane_by_public_id("w1:p2").map(|p| p.id.clone()), Some(second.clone()));
    assert_eq!(session.pane_by_public_id(&second).map(|p| p.id.clone()), Some(second));
    assert!(session.pane_by_public_id("w1:p99").is_none());
}

#[test]
fn closed_pane_numbers_are_not_reused() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    let first = first_pane_id(&sm);

    let second = sm
        .mutate(|m| m.split_pane(&first, Axis::Horizontal, Default::default()))
        .created_id
        .expect("second pane");
    sm.mutate(|m| m.close_pane(&second));
    let third = sm
        .mutate(|m| m.split_pane(&first, Axis::Vertical, Default::default()))
        .created_id
        .expect("third pane");

    let session = sm.snapshot().session;
    assert_eq!(session.public_id_of_pane(&third).as_deref(), Some("w1:p3"));
    assert!(session.pane_by_public_id("w1:p2").is_none());
}

#[test]
fn public_ids_survive_flush_and_reload() {
    let dir = TempDir::new();
    let sm = manager(&dir);
    let first = first_pane_id(&sm);
    let second = sm
        .mutate(|m| m.split_pane(&first, Axis::Horizontal, Default::default()))
        .created_id
        .expect("second pane");
    sm.flush();

    let on_disk = SessionStore::in_data_dir(&dir.0)
        .load()
        .expect("load session.json")
        .expect("session.json exists");
    assert_eq!(on_disk.public_id_of_pane(&second).as_deref(), Some("w1:p2"));

    let raw = std::fs::read_to_string(SessionStore::in_data_dir(&dir.0).file_path()).unwrap();
    assert!(raw.contains("\"number\""), "numbers are persisted: {raw}");
    assert!(raw.contains("\"nextPaneNumber\""), "counters are persisted: {raw}");

    let reloaded = manager(&dir);
    let session = reloaded.snapshot().session;
    assert_eq!(session.public_id_of_pane(&first).as_deref(), Some("w1:p1"));
    assert_eq!(session.public_id_of_pane(&second).as_deref(), Some("w1:p2"));
}

#[test]
fn session_json_without_numbers_upgrades_on_manager_load() {
    let dir = TempDir::new();
    {
        let sm = manager(&dir);
        sm.flush();
    }
    // Strip every public-number field to emulate a pre-IPC session.json.
    let path = SessionStore::in_data_dir(&dir.0).file_path().to_path_buf();
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    fn strip(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(map) => {
                for key in ["number", "nextTabNumber", "nextPaneNumber", "nextWorkspaceNumber"] {
                    map.remove(key);
                }
                map.values_mut().for_each(strip);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut value);
    std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

    let sm = manager(&dir);
    let pane = first_pane_id(&sm);
    assert_eq!(
        sm.snapshot().session.public_id_of_pane(&pane).as_deref(),
        Some("w1:p1")
    );
}
