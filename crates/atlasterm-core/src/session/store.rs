//! Atomic session persistence with corrupt/future-version backups and rolling snapshots.

use chrono::Utc;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use thiserror::Error;

use crate::session::types::{Session, CURRENT_SESSION_VERSION};

const MAX_BACKUPS: usize = 3;
const MAX_SNAPSHOTS: usize = 5;

#[derive(Debug, Error)]
pub enum SessionStoreError {
    #[error("I/O error accessing session store: {0}")]
    Io(#[from] io::Error),
    #[error("failed to serialize session JSON: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// Manages `session.json`, `session-backups/`, and `session-snapshots/` inside a data directory.
#[derive(Debug, Clone)]
pub struct SessionStore {
    file_path: PathBuf,
    backups_dir: PathBuf,
    snapshots_dir: PathBuf,
}

impl SessionStore {
    pub fn in_data_dir(data_dir: impl AsRef<Path>) -> Self {
        let root = data_dir.as_ref();
        Self {
            file_path: root.join("session.json"),
            backups_dir: root.join("session-backups"),
            snapshots_dir: root.join("session-snapshots"),
        }
    }

    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    /// Loads `session.json`.
    ///
    /// - Missing file → `Ok(None)`.
    /// - Corrupt JSON or unsupported future schema version → backs up to `session-backups/`
    ///   (retaining newest 3) and returns `Ok(None)` so the app recovers cleanly.
    pub fn load(&self) -> Result<Option<Session>, SessionStoreError> {
        if !self.file_path.is_file() {
            return Ok(None);
        }

        let raw = fs::read_to_string(&self.file_path)?;
        match serde_json::from_str::<Session>(&raw) {
            Ok(session) if session.version <= CURRENT_SESSION_VERSION => Ok(Some(session)),
            Ok(_future_version) => {
                self.backup_file("unsupported-version")?;
                Ok(None)
            }
            Err(_) => {
                self.backup_file("corrupt")?;
                let _ = fs::remove_file(&self.file_path);
                Ok(None)
            }
        }
    }

    /// Atomically writes `session.json` and records a rolling snapshot.
    pub fn save(&self, session: &Session) -> Result<(), SessionStoreError> {
        if let Some(parent) = self.file_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let json = serde_json::to_string_pretty(session)?;
        let tmp_path = self.file_path.with_extension("json.tmp");
        fs::write(&tmp_path, &json)?;

        // On Windows, `fs::rename` fails if destination exists; remove or overwrite safely.
        if self.file_path.exists() {
            let _ = fs::remove_file(&self.file_path);
        }
        fs::rename(&tmp_path, &self.file_path)?;

        let _ = self.write_snapshot(&json);
        Ok(())
    }

    fn backup_file(&self, reason: &str) -> io::Result<()> {
        fs::create_dir_all(&self.backups_dir)?;
        let stamp = Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
        let target = self
            .backups_dir
            .join(format!("session-{stamp}-{reason}.json"));
        fs::copy(&self.file_path, target)?;
        prune_oldest_json_files(&self.backups_dir, MAX_BACKUPS)?;
        Ok(())
    }

    fn write_snapshot(&self, json: &str) -> io::Result<()> {
        fs::create_dir_all(&self.snapshots_dir)?;
        let stamp = Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
        let target = self.snapshots_dir.join(format!("session-{stamp}.json"));
        fs::write(target, json)?;
        prune_oldest_json_files(&self.snapshots_dir, MAX_SNAPSHOTS)?;
        Ok(())
    }
}

fn prune_oldest_json_files(dir: &Path, keep: usize) -> io::Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();

    if entries.len() <= keep {
        return Ok(());
    }
    entries.sort();
    let drop_count = entries.len().saturating_sub(keep);
    for path in entries.into_iter().take(drop_count) {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::model::SessionModel;
    use crate::session::split_node::GridOrientation;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atlasterm-store-test-{}-{}",
            label,
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn save_and_load_round_trips_shaped_grids_and_sections() {
        let dir = temp_dir("roundtrip");
        let store = SessionStore::in_data_dir(&dir);
        assert!(store.load().expect("missing returns None").is_none());

        let mut model = SessionModel::with_noop_probe(r"C:\Workspace\AtlasTerm-win");
        model.create_section("Backend", Some(r"C:\Workspace\AtlasTerm-win"));
        model.set_layout(3, GridOrientation::Horizontal, None);

        let expected = model.snapshot();
        store.save(&expected).expect("save should succeed");
        let loaded = store.load().expect("load should succeed").expect("some session");
        assert_eq!(loaded, expected);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_and_future_version_files_rotate_into_backups() {
        let dir = temp_dir("corrupt");
        let store = SessionStore::in_data_dir(&dir);

        // Corrupt JSON is backed up and removed.
        fs::write(store.file_path(), "{ not valid json").unwrap();
        assert!(store.load().expect("corrupt recovers cleanly").is_none());
        assert!(!store.file_path().exists());

        // Future schema version is backed up and returns None.
        fs::write(store.file_path(), r#"{"v": 999, "workspaces": []}"#).unwrap();
        assert!(store.load().expect("future version recovers").is_none());

        let backups: Vec<_> = fs::read_dir(dir.join("session-backups"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(backups.len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_legacy_v1_session_without_grid_fields() {
        let dir = temp_dir("legacy-v1");
        let store = SessionStore::in_data_dir(&dir);
        let legacy = r#"{
            "v": 1,
            "workspaces": [
                {
                    "id": "ws-1",
                    "name": "Home",
                    "root": "C:\\Users\\Gary",
                    "tabs": [
                        {
                            "id": "tab-1",
                            "layout": {
                                "type": "pane",
                                "pane": {
                                    "id": "pane-1",
                                    "cwd": "C:\\Users\\Gary",
                                    "title": "PowerShell"
                                }
                            },
                            "focusedPaneId": "pane-1"
                        }
                    ],
                    "selectedTabId": "tab-1"
                }
            ],
            "focusedWorkspaceId": "ws-1"
        }"#;
        fs::write(store.file_path(), legacy).unwrap();
        let loaded = store.load().unwrap().expect("v1 loads cleanly");
        assert_eq!(loaded.workspaces.len(), 1);
        assert!(!loaded.workspaces[0].tabs[0].is_grid);
        assert_eq!(loaded.workspaces[0].tabs[0].grid_shape, None);

        let _ = fs::remove_dir_all(&dir);
    }
}
