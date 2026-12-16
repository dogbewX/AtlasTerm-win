//! Thread-safe `config.json` persistence: re-read before every write, atomic temp-file rename,
//! corrupt-file backups (newest 3 kept).

use chrono::Utc;
use serde_json::{Map, Value};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use thiserror::Error;

use super::{AppConfig, RUST_OWNED_KEYS};
use crate::agents::split_command_tokens;

const MAX_BACKUPS: usize = 3;

/// Why `apply_patch` refused a patch. The file is never touched on rejection.
#[derive(Debug, Error)]
pub enum ConfigPatchError {
    #[error("unknown config key: {0}")]
    UnknownKey(String),
    #[error("config key is not writable: {0}")]
    ReadOnlyKey(String),
    #[error("invalid value for {key}: {message}")]
    InvalidValue { key: String, message: String },
    #[error("I/O error writing config: {0}")]
    Io(#[from] io::Error),
}

/// Owns `config.json` and its `config-backups/` sibling directory.
#[derive(Debug)]
pub struct ConfigStore {
    file_path: PathBuf,
    backups_dir: PathBuf,
    lock: Mutex<()>,
}

impl ConfigStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let file_path = path.into();
        let backups_dir = file_path
            .parent()
            .map(|p| p.join("config-backups"))
            .unwrap_or_else(|| PathBuf::from("config-backups"));
        Self {
            file_path,
            backups_dir,
            lock: Mutex::new(()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.file_path
    }

    /// Loads the config: defaults when missing; malformed or non-object JSON is backed up and
    /// replaced by defaults. The result is always normalized.
    pub fn load(&self) -> AppConfig {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.read_from_disk().unwrap_or_default()
    }

    /// Re-reads the file, applies `f`, normalizes and atomically saves. Returns the saved config.
    pub fn update(&self, f: impl FnOnce(&mut AppConfig)) -> io::Result<AppConfig> {
        self.try_update(|cfg| {
            f(cfg);
            Ok::<(), io::Error>(())
        })
    }

    /// Merges a partial snake_case patch from the UI. Unknown keys, wrong types and Rust-owned
    /// keys are rejected; a nested `mouse` object is merged key by key.
    pub fn apply_patch(&self, patch: &Map<String, Value>) -> Result<AppConfig, ConfigPatchError> {
        let known = AppConfig::known_keys();
        for key in patch.keys() {
            if RUST_OWNED_KEYS.contains(&key.as_str()) {
                return Err(ConfigPatchError::ReadOnlyKey(key.clone()));
            }
            if !known.iter().any(|k| k == key) {
                return Err(ConfigPatchError::UnknownKey(key.clone()));
            }
        }
        if let Some(mouse) = patch.get("mouse") {
            let Some(mouse_obj) = mouse.as_object() else {
                return Err(ConfigPatchError::InvalidValue {
                    key: "mouse".into(),
                    message: "expected an object".into(),
                });
            };
            let mouse_known = match serde_json::to_value(super::MousePreferences::default()) {
                Ok(Value::Object(m)) => m,
                _ => Map::new(),
            };
            for key in mouse_obj.keys() {
                if !mouse_known.contains_key(key) {
                    return Err(ConfigPatchError::UnknownKey(format!("mouse.{key}")));
                }
            }
        }

        self.try_update(|cfg| {
            let mut root = match serde_json::to_value(&*cfg) {
                Ok(Value::Object(m)) => m,
                _ => Map::new(),
            };
            for (key, value) in patch {
                if key == "mouse" {
                    let base = root
                        .entry("mouse".to_string())
                        .or_insert_with(|| Value::Object(Map::new()));
                    if let (Some(base_obj), Some(patch_obj)) =
                        (base.as_object_mut(), value.as_object())
                    {
                        for (mk, mv) in patch_obj {
                            base_obj.insert(mk.clone(), mv.clone());
                        }
                    }
                } else {
                    root.insert(key.clone(), value.clone());
                }
            }
            let merged: AppConfig = serde_json::from_value(Value::Object(root)).map_err(|e| {
                let key = patch.keys().cloned().collect::<Vec<_>>().join(", ");
                ConfigPatchError::InvalidValue {
                    key,
                    message: e.to_string(),
                }
            })?;
            *cfg = merged;
            Ok(())
        })
    }

    /// Saves or removes the launch-command override for an agent manifest id.
    /// `None` or a blank line removes it; otherwise the line is split into argv.
    pub fn set_launch_override(
        &self,
        id: &str,
        command_line: Option<&str>,
    ) -> io::Result<AppConfig> {
        let argv = command_line
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(split_command_tokens)
            .filter(|v| !v.is_empty());
        self.update(|cfg| match argv {
            Some(argv) => {
                cfg.agent_launch_overrides.insert(id.to_string(), argv);
            }
            None => {
                cfg.agent_launch_overrides.remove(id);
            }
        })
    }

    fn try_update<E: From<io::Error>>(
        &self,
        f: impl FnOnce(&mut AppConfig) -> Result<(), E>,
    ) -> Result<AppConfig, E> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = self.read_from_disk()?;
        f(&mut cfg)?;
        let cfg = cfg.normalized();
        self.write(&cfg)?;
        Ok(cfg)
    }

    /// Only a missing file maps to defaults; any other read error (sharing violation, access
    /// denied, path is a directory) is returned so writers never overwrite a file they could not read.
    fn read_from_disk(&self) -> io::Result<AppConfig> {
        let raw = match fs::read(&self.file_path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(AppConfig::default()),
            Err(err) => return Err(err),
        };
        let text = String::from_utf8_lossy(&raw);
        let text = text.trim_start_matches('\u{feff}');
        if text.trim().is_empty() {
            return Ok(AppConfig::default());
        }
        Ok(match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(obj)) => AppConfig::from_object(&obj).normalized(),
            _ => {
                let _ = self.backup_corrupt();
                AppConfig::default()
            }
        })
    }

    fn write(&self, cfg: &AppConfig) -> io::Result<()> {
        if let Some(parent) = self.file_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let mut json = serde_json::to_string_pretty(cfg).map_err(io::Error::other)?;
        json.push('\n');
        let tmp_path = self.file_path.with_extension("json.tmp");
        fs::write(&tmp_path, json)?;
        if let Err(err) = fs::rename(&tmp_path, &self.file_path) {
            // Fallback for platforms where rename over an existing file fails.
            let _ = fs::remove_file(&self.file_path);
            if fs::rename(&tmp_path, &self.file_path).is_err() {
                let _ = fs::remove_file(&tmp_path);
                return Err(err);
            }
        }
        Ok(())
    }

    fn backup_corrupt(&self) -> io::Result<()> {
        fs::create_dir_all(&self.backups_dir)?;
        let stamp = Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
        let target = self
            .backups_dir
            .join(format!("config-{stamp}-corrupt.json"));
        fs::copy(&self.file_path, target)?;
        prune_oldest_json_files(&self.backups_dir, MAX_BACKUPS)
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
    let drop_count = entries.len() - keep;
    for path in entries.into_iter().take(drop_count) {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ClipboardTarget;

    fn temp_store(label: &str) -> (PathBuf, ConfigStore) {
        let dir = std::env::temp_dir().join(format!(
            "atlasterm-config-test-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        let store = ConfigStore::new(dir.join("config.json"));
        (dir, store)
    }

    fn patch(json: &str) -> Map<String, Value> {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn unreadable_file_fails_update_without_writing() {
        let (dir, store) = temp_store("unreadable");
        fs::create_dir_all(store.path()).unwrap();
        assert_eq!(store.load(), AppConfig::default());
        assert!(store.update(|cfg| cfg.eula_accepted_version = 1).is_err());
        assert!(store
            .set_launch_override("claude", Some("claude --x"))
            .is_err());
        assert!(matches!(
            store.apply_patch(&patch(r#"{"font_size": 14}"#)),
            Err(ConfigPatchError::Io(_))
        ));
        assert!(store.path().is_dir());
        assert!(!store.path().with_extension("json.tmp").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_file_gives_defaults() {
        let (dir, store) = temp_store("missing");
        assert_eq!(store.load(), AppConfig::default());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn offered_only_file_loads_defaults_plus_list() {
        let (dir, store) = temp_store("offered");
        fs::write(store.path(), r#"{"offered_integrations":["claude"]}"#).unwrap();
        let cfg = store.load();
        assert_eq!(cfg.offered_integrations, vec!["claude".to_string()]);
        assert_eq!(
            AppConfig {
                offered_integrations: Vec::new(),
                ..cfg
            },
            AppConfig::default()
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn unknown_key_survives_update_and_no_tmp_remains() {
        let (dir, store) = temp_store("unknown");
        fs::write(store.path(), r#"{"future_key":{"a":1}}"#).unwrap();
        store.update(|c| c.font_size = 15).unwrap();
        let raw: Value = serde_json::from_str(&fs::read_to_string(store.path()).unwrap()).unwrap();
        assert_eq!(raw["future_key"]["a"], 1);
        assert_eq!(raw["font_size"], 15);
        assert!(!dir.join("config.json.tmp").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn malformed_json_gives_defaults_and_one_backup() {
        let (dir, store) = temp_store("corrupt");
        fs::write(store.path(), "{ not json").unwrap();
        assert_eq!(store.load(), AppConfig::default());
        let backups: Vec<_> = fs::read_dir(dir.join("config-backups"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(backups.len(), 1);
        assert!(backups[0].starts_with("config-") && backups[0].ends_with("-corrupt.json"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn non_object_json_is_backed_up() {
        let (dir, store) = temp_store("array");
        fs::write(store.path(), "[1,2]").unwrap();
        assert_eq!(store.load(), AppConfig::default());
        assert_eq!(fs::read_dir(dir.join("config-backups")).unwrap().count(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn load_normalizes_values() {
        let (dir, store) = temp_store("normalize");
        fs::write(
            store.path(),
            r#"{"font_size":40,"command_output_limit_kb":50,"session_history_days":7,"terminal_theme":""}"#,
        )
        .unwrap();
        let cfg = store.load();
        assert_eq!(cfg.font_size, 28);
        assert_eq!(cfg.command_output_limit_kb, 32);
        assert_eq!(cfg.session_history_days, 90);
        assert_eq!(cfg.terminal_theme, "match");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn external_write_between_load_and_update_is_preserved() {
        let (dir, store) = temp_store("external");
        let _ = store.load();
        fs::write(store.path(), r#"{"offered_integrations":["codex"]}"#).unwrap();
        let saved = store.update(|c| c.name_new_sessions = false).unwrap();
        assert_eq!(saved.offered_integrations, vec!["codex".to_string()]);
        assert_eq!(store.load().offered_integrations, vec!["codex".to_string()]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn apply_patch_rejects_and_leaves_file_unchanged() {
        let (dir, store) = temp_store("patch-reject");
        store.update(|c| c.font_size = 14).unwrap();
        let before = fs::read(store.path()).unwrap();
        for bad in [
            r#"{"nope":1}"#,
            r#"{"eula_accepted_version":1}"#,
            r#"{"offered_integrations":["x"]}"#,
            r#"{"update_last_check_unix":1.0}"#,
            r#"{"agent_launch_overrides":{}}"#,
            r#"{"font_size":"large"}"#,
            r#"{"mouse":{"bogus":true}}"#,
            r#"{"mouse":{"right_click":"explode"}}"#,
        ] {
            assert!(
                store.apply_patch(&patch(bad)).is_err(),
                "{bad} should be rejected"
            );
        }
        assert!(matches!(
            store.apply_patch(&patch(r#"{"nope":1}"#)),
            Err(ConfigPatchError::UnknownKey(_))
        ));
        assert!(matches!(
            store.apply_patch(&patch(r#"{"eula_accepted_version":1}"#)),
            Err(ConfigPatchError::ReadOnlyKey(_))
        ));
        assert_eq!(fs::read(store.path()).unwrap(), before);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn apply_patch_merges_partial_mouse_object() {
        let (dir, store) = temp_store("patch-mouse");
        store
            .apply_patch(&patch(r#"{"mouse":{"warn_on_multiline_paste":false}}"#))
            .unwrap();
        let cfg = store
            .apply_patch(&patch(
                r#"{"mouse":{"copy_on_select":"clipboard"},"font_size":16}"#,
            ))
            .unwrap();
        assert!(!cfg.mouse.warn_on_multiline_paste);
        assert_eq!(cfg.mouse.copy_on_select, ClipboardTarget::Clipboard);
        assert!(cfg.mouse.report_mouse_to_apps);
        assert_eq!(cfg.font_size, 16);
        assert_eq!(store.load(), cfg);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn set_launch_override_splits_and_removes() {
        let (dir, store) = temp_store("override");
        let cfg = store
            .set_launch_override("claude", Some(r#"claude --model "opus 5" -c"#))
            .unwrap();
        assert_eq!(
            cfg.agent_launch_overrides.get("claude"),
            Some(&vec![
                "claude".to_string(),
                "--model".to_string(),
                "opus 5".to_string(),
                "-c".to_string()
            ])
        );
        let cfg = store.set_launch_override("claude", Some("   ")).unwrap();
        assert!(!cfg.agent_launch_overrides.contains_key("claude"));
        store.set_launch_override("codex", Some("codex")).unwrap();
        let cfg = store.set_launch_override("codex", None).unwrap();
        assert!(cfg.agent_launch_overrides.is_empty());
        let _ = fs::remove_dir_all(dir);
    }
}
