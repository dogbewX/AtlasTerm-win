//! First-launch Integration Offer state: which hook kinds to offer, and the `offered_integrations`
//! key in `%LOCALAPPDATA%\AtlasTerm\config.json`.

use std::path::Path;

use serde_json::{Map, Value};

use super::file_system::FileSystem;
use super::installer::{render_json, IntegrationError, IntegrationMechanism, IntegrationStatus};

/// The `config.json` key holding the kinds already offered.
pub const OFFERED_INTEGRATIONS_KEY: &str = "offered_integrations";

/// Hook kinds whose CLI was found, that are not installed, and that were not offered before.
pub fn pending_offer(statuses: &[IntegrationStatus], offered: &[String]) -> Vec<IntegrationStatus> {
    statuses
        .iter()
        .filter(|s| {
            s.mechanism == IntegrationMechanism::Hook
                && s.cli_path.is_some()
                && !s.installed
                && !offered.contains(&s.kind)
        })
        .cloned()
        .collect()
}

fn offered_from(root: &Map<String, Value>) -> Vec<String> {
    let mut kinds: Vec<String> = Vec::new();
    if let Some(items) = root.get(OFFERED_INTEGRATIONS_KEY).and_then(Value::as_array) {
        for kind in items.iter().filter_map(Value::as_str) {
            if !kinds.iter().any(|k| k == kind) {
                kinds.push(kind.to_string());
            }
        }
    }
    kinds
}

/// `Ok(None)` for a missing or blank file; `Err` for malformed JSON or a non-object root.
fn read_config<F: FileSystem + ?Sized>(
    fs: &F,
    config_path: &Path,
) -> Result<Option<Map<String, Value>>, IntegrationError> {
    if !fs.file_exists(config_path) {
        return Ok(None);
    }
    let data = fs
        .read(config_path)
        .map_err(|e| IntegrationError::Io(format!("{}: {e}", config_path.display())))?;
    if data.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    match serde_json::from_slice::<Value>(&data) {
        Ok(Value::Object(root)) => Ok(Some(root)),
        _ => Err(IntegrationError::InvalidJson {
            path: config_path.display().to_string(),
        }),
    }
}

/// The kinds already offered; empty for a missing or malformed file.
pub fn load_offered<F: FileSystem + ?Sized>(fs: &F, config_path: &Path) -> Vec<String> {
    match read_config(fs, config_path) {
        Ok(Some(root)) => offered_from(&root),
        _ => Vec::new(),
    }
}

/// Adds `kinds` to `offered_integrations`, keeping existing order, dropping duplicates and every
/// other top-level key. Creates the file when missing; refuses a malformed file and leaves it as is.
pub fn mark_offered<F: FileSystem + ?Sized>(
    fs: &F,
    config_path: &Path,
    kinds: &[String],
) -> Result<(), IntegrationError> {
    let existing = read_config(fs, config_path)?;
    let existed = existing.is_some();
    let mut root = existing.unwrap_or_default();
    let mut offered = offered_from(&root);
    for kind in kinds {
        if !offered.contains(kind) {
            offered.push(kind.clone());
        }
    }
    root.insert(
        OFFERED_INTEGRATIONS_KEY.into(),
        Value::Array(offered.into_iter().map(Value::String).collect()),
    );
    if !existed {
        if let Some(parent) = config_path.parent() {
            fs.create_dir_all(parent)
                .map_err(|e| IntegrationError::Io(format!("{}: {e}", parent.display())))?;
        }
    }
    fs.write(config_path, &render_json(Value::Object(root)))
        .map_err(|e| IntegrationError::Io(format!("{}: {e}", config_path.display())))
}
