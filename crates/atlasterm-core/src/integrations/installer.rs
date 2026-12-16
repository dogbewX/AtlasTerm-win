//! Installs, removes and reports the per-agent hooks that tell AtlasTerm an agent's session id.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::cli_locator::AgentCLILocator;
use super::file_system::FileSystem;
use super::hook_targets::AgentHookTarget;
use crate::agents::manifest::bundled_manifests;

/// How AtlasTerm learns an agent's session id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IntegrationMechanism {
    /// A hook in the agent's config reports the session id through `atlas`.
    Hook,
    None,
}

impl IntegrationMechanism {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hook => "hook",
            Self::None => "none",
        }
    }
}

impl fmt::Display for IntegrationMechanism {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One kind's integration state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationStatus {
    pub kind: String,
    pub mechanism: IntegrationMechanism,
    pub installed: bool,
    pub version: Option<u32>,
    pub config_path: Option<String>,
    /// Where the agent's CLI was found; `None` when it was not.
    pub cli_path: Option<String>,
    pub note: Option<String>,
}

impl IntegrationStatus {
    /// `installed vN`, `not installed` or `—`.
    pub fn state_text(&self) -> String {
        match self.mechanism {
            IntegrationMechanism::Hook if self.installed => {
                format!("installed v{}", self.version.unwrap_or(1))
            }
            IntegrationMechanism::Hook => "not installed".to_string(),
            IntegrationMechanism::None => "—".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IntegrationError {
    #[error("no integration for {kind}")]
    NoIntegration { kind: String },
    #[error("{path} is not valid JSON; left unchanged")]
    InvalidJson { path: String },
    #[error("no backup at {path}")]
    NoBackup { path: String },
    #[error("{0}")]
    Io(String),
}

fn io_error(path: &Path, error: std::io::Error) -> IntegrationError {
    IntegrationError::Io(format!("{}: {error}", path.display()))
}

/// Recursively rebuilds `value` with object keys in sorted order (independent of `serde_json`'s
/// `preserve_order` feature).
pub(crate) fn sorted_value(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(k, v)| (k, sorted_value(v))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted_value).collect()),
        other => other,
    }
}

/// Pretty-printed JSON with sorted keys and a trailing newline.
pub(crate) fn render_json(value: Value) -> Vec<u8> {
    let mut out = serde_json::to_vec_pretty(&sorted_value(value)).unwrap_or_default();
    out.push(b'\n');
    out
}

/// Every bundled manifest id, in manifest order.
pub fn default_kinds() -> Vec<String> {
    bundled_manifests()
        .map(|manifests| manifests.into_iter().map(|m| m.id).collect())
        .unwrap_or_default()
}

pub struct IntegrationInstaller {
    pub fs: Arc<dyn FileSystem>,
    pub env: HashMap<String, String>,
    /// Absolute path of the installed `atlas.exe` every hook command runs.
    pub atlas_path: PathBuf,
    /// Every kind `status()` reports, in display order.
    pub kinds: Vec<String>,
}

impl IntegrationInstaller {
    pub const BACKUP_SUFFIX: &'static str = ".atlasterm-bak";

    /// An installer reporting every bundled manifest kind.
    pub fn new(fs: Arc<dyn FileSystem>, env: HashMap<String, String>, atlas_path: impl Into<PathBuf>) -> Self {
        Self {
            fs,
            env,
            atlas_path: atlas_path.into(),
            kinds: default_kinds(),
        }
    }

    pub fn with_kinds(mut self, kinds: Vec<String>) -> Self {
        self.kinds = kinds;
        self
    }

    pub fn mechanism(kind: &str) -> IntegrationMechanism {
        if AgentHookTarget::target(kind).is_some() {
            IntegrationMechanism::Hook
        } else {
            IntegrationMechanism::None
        }
    }

    /// The config file the hook for `kind` lives in; `None` for kinds without a hook.
    pub fn config_path(&self, kind: &str) -> Option<PathBuf> {
        AgentHookTarget::target(kind).map(|t| t.config_path(&self.env))
    }

    /// The command installed for `kind`; `None` for kinds without a hook.
    pub fn hook_command(&self, kind: &str) -> Option<String> {
        AgentHookTarget::target(kind).map(|t| t.command(&self.atlas_path))
    }

    /// `<path>.atlasterm-bak`.
    pub fn backup_path(path: &Path) -> PathBuf {
        let mut text = path.as_os_str().to_os_string();
        text.push(Self::BACKUP_SUFFIX);
        PathBuf::from(text)
    }

    fn target(kind: &str) -> Result<AgentHookTarget, IntegrationError> {
        AgentHookTarget::target(kind).ok_or_else(|| IntegrationError::NoIntegration {
            kind: kind.to_string(),
        })
    }

    pub fn install(&self, kind: &str) -> Result<String, IntegrationError> {
        let target = Self::target(kind)?;
        let path = target.config_path(&self.env);
        let existing = self.read_settings(&path)?;
        let entry = target.entry(&self.atlas_path);
        let root = target
            .installing(&entry, existing.as_ref().unwrap_or(&Map::new()))
            .ok_or_else(|| IntegrationError::InvalidJson {
                path: path.display().to_string(),
            })?;
        self.write(root, &path, existing.is_some())?;
        let mut message = format!(
            "Installed {kind} integration v{} in {}",
            AgentHookTarget::VERSION,
            path.display()
        );
        if let Some(note) = target.install_note {
            message.push('\n');
            message.push_str(note);
        }
        Ok(message)
    }

    pub fn uninstall(&self, kind: &str, restore_backup: bool) -> Result<String, IntegrationError> {
        let target = Self::target(kind)?;
        let path = target.config_path(&self.env);
        if restore_backup {
            let backup = Self::backup_path(&path);
            if !self.fs.file_exists(&backup) {
                return Err(IntegrationError::NoBackup {
                    path: backup.display().to_string(),
                });
            }
            self.fs.copy(&backup, &path).map_err(|e| io_error(&path, e))?;
            self.fs.remove(&backup).map_err(|e| io_error(&backup, e))?;
            return Ok(format!("Restored {} from {}", path.display(), backup.display()));
        }

        let not_installed = || format!("{kind} integration is not installed");
        let Some(existing) = self.read_settings(&path)? else {
            return Ok(not_installed());
        };
        let Some(root) = target.uninstalling(&existing) else {
            return Ok(not_installed());
        };
        if target.removes_empty_file && target.is_empty(&root) {
            self.fs.remove(&path).map_err(|e| io_error(&path, e))?;
        } else {
            self.write_settings(root, &path)?;
        }
        Ok(format!("Removed {kind} integration from {}", path.display()))
    }

    /// Rewrites every installed hook whose command differs from the current one. Never adds an
    /// entry; skips files without one and files with invalid JSON.
    pub fn refresh_installed(&self) -> Vec<String> {
        let mut messages = Vec::new();
        for target in AgentHookTarget::all() {
            let path = target.config_path(&self.env);
            let Ok(Some(existing)) = self.read_settings(&path) else { continue };
            let Some(root) = target.refreshing(&existing, &self.atlas_path) else { continue };
            match self.write(root, &path, true) {
                Ok(()) => messages.push(format!(
                    "Updated {} integration in {}",
                    target.kind,
                    path.display()
                )),
                Err(error) => messages.push(format!("{}: error: {error}", target.kind)),
            }
        }
        messages
    }

    pub fn status(&self) -> Vec<IntegrationStatus> {
        let locator = AgentCLILocator::new(self.fs.clone(), self.env.clone());
        self.kinds
            .iter()
            .map(|kind| {
                let cli_path = locator.path(kind).map(|p| p.display().to_string());
                let Some(target) = AgentHookTarget::target(kind) else {
                    return IntegrationStatus {
                        kind: kind.clone(),
                        mechanism: IntegrationMechanism::None,
                        installed: false,
                        version: None,
                        config_path: None,
                        cli_path,
                        note: None,
                    };
                };
                let path = target.config_path(&self.env);
                let version = self
                    .read_settings(&path)
                    .ok()
                    .flatten()
                    .and_then(|root| target.installed_version(&root));
                IntegrationStatus {
                    kind: kind.clone(),
                    mechanism: IntegrationMechanism::Hook,
                    installed: version.is_some(),
                    version,
                    config_path: Some(path.display().to_string()),
                    cli_path,
                    note: None,
                }
            })
            .collect()
    }

    /// `None` for a missing file; `{}` for an empty or whitespace-only file.
    fn read_settings(&self, path: &Path) -> Result<Option<Map<String, Value>>, IntegrationError> {
        if !self.fs.file_exists(path) {
            return Ok(None);
        }
        let data = self.fs.read(path).map_err(|e| io_error(path, e))?;
        if data.iter().all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r')) {
            return Ok(Some(Map::new()));
        }
        match serde_json::from_slice::<Value>(&data) {
            Ok(Value::Object(root)) => Ok(Some(root)),
            _ => Err(IntegrationError::InvalidJson {
                path: path.display().to_string(),
            }),
        }
    }

    /// Backs up an existing file once before its first edit, or creates the parent of a new one,
    /// then writes.
    fn write(&self, root: Map<String, Value>, path: &Path, existed: bool) -> Result<(), IntegrationError> {
        if existed {
            let backup = Self::backup_path(path);
            if !self.fs.file_exists(&backup) {
                self.fs.copy(path, &backup).map_err(|e| io_error(&backup, e))?;
            }
        } else if let Some(parent) = path.parent() {
            self.fs.create_dir_all(parent).map_err(|e| io_error(parent, e))?;
        }
        self.write_settings(root, path)
    }

    fn write_settings(&self, root: Map<String, Value>, path: &Path) -> Result<(), IntegrationError> {
        self.fs
            .write(path, &render_json(Value::Object(root)))
            .map_err(|e| io_error(path, e))
    }
}
