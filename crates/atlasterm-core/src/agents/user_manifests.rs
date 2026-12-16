//! User agent manifests from `%LOCALAPPDATA%\AtlasTerm\agents\*.json`, merged over the bundled set.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

use crate::agents::manifest::{AgentManifest, CompiledManifest};
use crate::theme::custom::json_files_sorted;

/// A user manifest file that could not be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestLoadError {
    pub file: String,
    pub message: String,
}

/// Reads `*.json` files in name order. Invalid JSON and regexes that fail to compile are
/// reported and skipped. A missing directory gives no manifests and no errors.
pub fn load_user_manifests(dir: &Path) -> (Vec<AgentManifest>, Vec<ManifestLoadError>) {
    let mut manifests = Vec::new();
    let mut errors = Vec::new();
    for path in json_files_sorted(dir) {
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let raw = match fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(e) => {
                errors.push(ManifestLoadError {
                    file,
                    message: e.to_string(),
                });
                continue;
            }
        };
        let manifest: AgentManifest = match serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        {
            Ok(m) => m,
            Err(e) => {
                errors.push(ManifestLoadError {
                    file,
                    message: format!("invalid JSON: {e}"),
                });
                continue;
            }
        };
        if let Err(e) = CompiledManifest::compile(manifest.clone()) {
            errors.push(ManifestLoadError {
                file,
                message: format!("invalid regex: {e}"),
            });
            continue;
        }
        manifests.push(manifest);
    }
    (manifests, errors)
}

/// A user manifest replaces the bundled one with the same `id` in place; new ids are appended
/// in user-file order.
pub fn merge_manifests(
    bundled: Vec<AgentManifest>,
    user: Vec<AgentManifest>,
) -> Vec<AgentManifest> {
    let mut merged = bundled;
    for manifest in user {
        if let Some(slot) = merged.iter_mut().find(|m| m.id == manifest.id) {
            *slot = manifest;
        } else {
            merged.push(manifest);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::manifest::bundled_manifests;
    use std::path::PathBuf;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atlasterm-user-manifests-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn manifest_json(id: &str, display: &str, regex: &str) -> String {
        serde_json::json!({
            "id": id,
            "displayName": display,
            "processNames": [id],
            "launchCommand": [id],
            "patterns": [{"state": "blocked", "regex": regex, "scope": "last", "lines": 5}]
        })
        .to_string()
    }

    #[test]
    fn user_manifest_replaces_in_place_and_new_ids_append() {
        let dir = temp_dir("merge");
        fs::write(
            dir.join("claude.json"),
            manifest_json("claude", "My Claude", "Allow\\?"),
        )
        .unwrap();
        fs::write(dir.join("zeta.json"), manifest_json("zeta", "Zeta", "ok")).unwrap();
        fs::write(dir.join("readme.txt"), "not json").unwrap();
        let (user, errors) = load_user_manifests(&dir);
        assert!(errors.is_empty());
        assert_eq!(user.len(), 2);

        let bundled = bundled_manifests().unwrap();
        let claude_idx = bundled.iter().position(|m| m.id == "claude").unwrap();
        let merged = merge_manifests(bundled.clone(), user);
        assert_eq!(merged.len(), bundled.len() + 1);
        assert_eq!(merged[claude_idx].display_name, "My Claude");
        assert_eq!(merged.last().unwrap().id, "zeta");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_json_and_regex_are_reported_and_skipped() {
        let dir = temp_dir("errors");
        fs::write(dir.join("a-bad.json"), "{ nope").unwrap();
        fs::write(
            dir.join("b-regex.json"),
            manifest_json("b", "B", "(unclosed"),
        )
        .unwrap();
        fs::write(dir.join("c-ok.json"), manifest_json("c", "C", "fine")).unwrap();
        let (user, errors) = load_user_manifests(&dir);
        assert_eq!(
            user.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["c"]
        );
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].file, "a-bad.json");
        assert_eq!(errors[1].file, "b-regex.json");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_dir_keeps_bundled_set() {
        let dir =
            std::env::temp_dir().join(format!("atlasterm-no-agents-{}", uuid::Uuid::new_v4()));
        let (user, errors) = load_user_manifests(&dir);
        assert!(user.is_empty() && errors.is_empty());
        let merged = merge_manifests(bundled_manifests().unwrap(), user);
        assert_eq!(merged.len(), 17);
    }
}
