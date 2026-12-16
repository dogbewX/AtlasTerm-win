//! Shared helpers for the `integrations::*` acceptance tests.
//!
//! Every test file includes this with `#[path = "support/integrations.rs"] mod support;`.
//! All construction of spec types goes through here, so an API detail
//! (constructor shape, argument order) only needs adjusting in one place.
#![allow(dead_code)]

use atlasterm_core::integrations::{FileSystem, IntegrationInstaller, MemoryFileSystem};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const HOME: &str = r"C:\Users\t";
pub const ATLAS: &str = r"C:\Users\t\AppData\Local\AtlasTerm\bin\atlas.exe";
pub const OTHER_ATLAS: &str = r"D:\Moved\AtlasTerm\bin\atlas.exe";
pub const HOOK_KINDS: [&str; 4] = ["claude", "codex", "antigravity", "copilot"];

pub const CLAUDE_PATH: &str = r"C:\Users\t\.claude\settings.json";
pub const CODEX_PATH: &str = r"C:\Users\t\.codex\hooks.json";
pub const ANTIGRAVITY_PATH: &str = r"C:\Users\t\.gemini\config\hooks.json";
pub const COPILOT_PATH: &str = r"C:\Users\t\.copilot\hooks\atlasterm.json";
pub const OFFER_CONFIG: &str = r"C:\Users\t\AppData\Local\AtlasTerm\config.json";

pub const FORBIDDEN_SH: [&str; 6] = ["/bin/sh", "exec ", "/dev/null", "[ -n", "2>&1", "||"];

/// Environment with only `USERPROFILE` set, plus `pairs`.
pub fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    map.insert("USERPROFILE".to_string(), HOME.to_string());
    for (k, v) in pairs {
        map.insert((*k).to_string(), (*v).to_string());
    }
    map
}

/// Environment with exactly `pairs` (no `USERPROFILE`).
pub fn bare_env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

pub fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

pub fn mem() -> Arc<MemoryFileSystem> {
    Arc::new(MemoryFileSystem::default())
}

pub fn installer_with(
    fs: &Arc<MemoryFileSystem>,
    env: HashMap<String, String>,
    atlas: &str,
    kinds: &[&str],
) -> IntegrationInstaller {
    let fs: Arc<dyn FileSystem> = fs.clone();
    IntegrationInstaller {
        fs,
        env,
        atlas_path: PathBuf::from(atlas),
        kinds: strings(kinds),
    }
}

/// Installer over the four hook kinds, default env, default atlas path.
pub fn installer(fs: &Arc<MemoryFileSystem>) -> IntegrationInstaller {
    installer_with(fs, env(&[]), ATLAS, &HOOK_KINDS)
}

pub fn put(fs: &MemoryFileSystem, path: &str, data: &str) {
    fs.write(Path::new(path), data.as_bytes())
        .expect("memory write");
}

pub fn get_bytes(fs: &MemoryFileSystem, path: &str) -> Vec<u8> {
    fs.read(Path::new(path)).expect("memory read").to_vec()
}

pub fn get(fs: &MemoryFileSystem, path: &str) -> String {
    String::from_utf8(get_bytes(fs, path)).expect("utf8")
}

pub fn get_json(fs: &MemoryFileSystem, path: &str) -> Value {
    serde_json::from_str(&get(fs, path)).expect("file should hold valid JSON")
}

pub fn exists(fs: &MemoryFileSystem, path: &str) -> bool {
    fs.file_exists(Path::new(path))
}

pub fn backup_of(path: &str) -> String {
    format!("{path}.atlasterm-bak")
}

pub fn fixtures_dir() -> PathBuf {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
        .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string());
    PathBuf::from(manifest_dir)
        .join("tests")
        .join("fixtures")
        .join("integrations-win")
}

pub fn fixture(name: &str) -> String {
    std::fs::read_to_string(fixtures_dir().join(name)).expect("fixture should exist")
}

pub fn fixture_json(name: &str) -> Value {
    serde_json::from_str(&fixture(name)).expect("fixture should be valid JSON")
}

/// The cmd.exe / bash hook command form.
pub fn expected_command(kind: &str, atlas: &str) -> String {
    format!(
        "\"{atlas}\" pane report-agent-session --agent {kind} --stdin-json --hook-marker atlasterm-integration:{kind}:v1"
    )
}

/// Copilot's PowerShell hook command form.
pub fn expected_ps_command(kind: &str, atlas: &str) -> String {
    format!("& {}", expected_command(kind, atlas))
}

/// Pretty JSON with a trailing newline, the on-disk format the installer writes.
pub fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).expect("serialize") + "\n"
}

/// Counts objects anywhere in `v` that carry an AtlasTerm marker for `kind`.
pub fn count_marked(v: &Value, kind: &str) -> usize {
    let new_marker = format!("--hook-marker atlasterm-integration:{kind}:v");
    let legacy_marker = format!("# atlasterm-integration:{kind} v");
    match v {
        Value::Object(map) => {
            let here = map.values().any(|value| {
                value
                    .as_str()
                    .is_some_and(|s| s.contains(&new_marker) || s.contains(&legacy_marker))
            });
            usize::from(here) + map.values().map(|c| count_marked(c, kind)).sum::<usize>()
        }
        Value::Array(items) => items.iter().map(|c| count_marked(c, kind)).sum(),
        _ => 0,
    }
}

/// Every string value stored under one of the hook command keys anywhere in `v`.
pub fn command_strings(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    collect_commands(v, &mut out);
    out
}

fn collect_commands(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (k, value) in map {
                if matches!(k.as_str(), "command" | "bash" | "powershell") {
                    if let Some(s) = value.as_str() {
                        out.push(s.to_string());
                    }
                }
                collect_commands(value, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|c| collect_commands(c, out)),
        _ => {}
    }
}

/// `status()` serialized to JSON objects (camelCase field names).
pub fn statuses_json(installer: &IntegrationInstaller) -> Vec<Value> {
    installer
        .status()
        .iter()
        .map(|s| serde_json::to_value(s).expect("IntegrationStatus serializes"))
        .collect()
}

pub fn status_for(installer: &IntegrationInstaller, kind: &str) -> Value {
    statuses_json(installer)
        .into_iter()
        .find(|s| s["kind"] == kind)
        .unwrap_or_else(|| panic!("no status row for {kind}"))
}

/// A claude settings file with the legacy macOS `/bin/sh` hook (marker `# atlasterm-integration:claude v1`).
pub fn legacy_claude_settings() -> Value {
    serde_json::json!({
        "model": "opus",
        "hooks": {
            "SessionStart": [
                { "hooks": [ { "type": "command", "command": "echo mine", "timeout": 5 } ] },
                { "hooks": [ {
                    "type": "command",
                    "command": "[ -n \"$ATLASTERM_PANE\" ] || exit 0; A='/Applications/AtlasTerm.app/Contents/MacOS/atlas'; [ -x \"$A\" ] || exit 0; exec \"$A\" pane report-agent-session --agent claude --stdin-json >/dev/null 2>&1 # atlasterm-integration:claude v1",
                    "timeout": 10
                } ] }
            ]
        }
    })
}
