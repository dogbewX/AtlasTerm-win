//! Finds an agent's CLI on disk: `PATH` first, then the usual Windows install directories, because a
//! GUI app may start with a stale `PATH`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use super::file_system::FileSystem;
use super::hook_targets::{home_dir, join_win};
use crate::agents::manifest::bundled_manifests;

const ALLOWED_EXTENSIONS: [&str; 4] = [".EXE", ".CMD", ".BAT", ".PS1"];

/// Maps an agent kind to its executable through the bundled manifest's `launchCommand[0]`.
pub struct AgentCLILocator {
    pub fs: Arc<dyn FileSystem>,
    pub env: HashMap<String, String>,
}

fn trim_dir(entry: &str) -> &str {
    entry.trim().trim_matches('"').trim()
}

impl AgentCLILocator {
    pub fn new(fs: Arc<dyn FileSystem>, env: HashMap<String, String>) -> Self {
        Self { fs, env }
    }

    fn var(&self, name: &str) -> Option<&str> {
        self.env
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.trim().is_empty())
    }

    /// The executable name for `kind` (`claude`, `codex`, `agy`, `copilot`, ...); the kind itself
    /// when no manifest names one.
    pub fn executable_name(kind: &str) -> String {
        bundled_manifests()
            .ok()
            .and_then(|manifests| manifests.into_iter().find(|m| m.id == kind))
            .and_then(|m| m.launch_command.first().cloned().or_else(|| m.process_names.first().cloned()))
            .unwrap_or_else(|| kind.to_string())
    }

    /// `PATH` entries, `%APPDATA%\npm`, `%LOCALAPPDATA%\Programs[\<name>[\bin]]`, `<home>\.local\bin`
    /// and `<home>\.cargo\bin`.
    pub fn search_directories(&self, name: &str) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = self
            .var("PATH")
            .unwrap_or("")
            .split(';')
            .map(trim_dir)
            .filter(|entry| !entry.is_empty())
            .map(PathBuf::from)
            .collect();
        if let Some(appdata) = self.var("APPDATA") {
            dirs.push(join_win(appdata, &["npm"]));
        }
        if let Some(local) = self.var("LOCALAPPDATA") {
            dirs.push(join_win(local, &["Programs"]));
            dirs.push(join_win(local, &["Programs", name]));
            dirs.push(join_win(local, &["Programs", name, "bin"]));
        }
        let home = home_dir(&self.env);
        if !home.is_empty() {
            dirs.push(join_win(&home, &[".local", "bin"]));
            dirs.push(join_win(&home, &[".cargo", "bin"]));
        }
        dirs
    }

    /// `PATHEXT` entries among `.EXE;.CMD;.BAT;.PS1` (lowercased), else that list.
    pub fn extensions(&self) -> Vec<String> {
        let from_env: Vec<String> = self
            .var("PATHEXT")
            .unwrap_or("")
            .split(';')
            .map(|ext| ext.trim().to_ascii_uppercase())
            .filter(|ext| ALLOWED_EXTENSIONS.contains(&ext.as_str()))
            .collect();
        let list = if from_env.is_empty() {
            ALLOWED_EXTENSIONS.iter().map(|e| e.to_string()).collect()
        } else {
            from_env
        };
        let mut seen = Vec::new();
        for ext in list {
            let lower = ext.to_ascii_lowercase();
            if !seen.contains(&lower) {
                seen.push(lower);
            }
        }
        seen
    }

    /// The first existing executable for `kind`, or `None`.
    pub fn path(&self, kind: &str) -> Option<PathBuf> {
        let name = Self::executable_name(kind);
        let extensions = self.extensions();
        for dir in self.search_directories(&name) {
            let base = dir.to_string_lossy().into_owned();
            let candidates = extensions
                .iter()
                .map(|ext| format!("{name}{ext}"))
                .chain(std::iter::once(name.clone()));
            for file in candidates {
                let candidate = join_win(&base, &[&file]);
                if self.fs.is_file(&candidate) {
                    return Some(candidate);
                }
            }
        }
        None
    }
}
