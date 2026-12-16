//! Where and how each agent's config file holds the AtlasTerm session hook.
//!
//! Every target keeps its entries in an array two keys below the root (`root[outer_key][event_key]`).
//! Grouped targets wrap entries in `{"hooks": [...]}` groups, the Claude layout.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// One agent's hook location and entry shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentHookTarget {
    pub kind: &'static str,
    /// `root[outer_key][event_key]` holds the entry list.
    pub outer_key: &'static str,
    pub event_key: &'static str,
    /// Entries live in `{"hooks": [...]}` groups (Claude and Codex).
    pub grouped: bool,
    /// Entry keys holding the hook command (Copilot has `bash` and `powershell`).
    pub command_keys: &'static [&'static str],
    /// Entry key holding the timeout in seconds.
    pub timeout_key: &'static str,
    /// Top-level keys written alongside our entry (Copilot's `version`).
    pub root_defaults: &'static [(&'static str, i64)],
    /// Removes the file when nothing but `root_defaults` is left after uninstall.
    pub removes_empty_file: bool,
    /// Extra line appended to the install message.
    pub install_note: Option<&'static str>,
}

/// `%USERPROFILE%`, falling back to `%HOMEDRIVE%%HOMEPATH%`; empty when neither is set.
pub fn home_dir(env: &HashMap<String, String>) -> String {
    if let Some(profile) = env.get("USERPROFILE").filter(|v| !v.is_empty()) {
        return profile.clone();
    }
    let drive = env.get("HOMEDRIVE").map(String::as_str).unwrap_or("");
    let path = env.get("HOMEPATH").map(String::as_str).unwrap_or("");
    format!("{drive}{path}")
}

/// Joins Windows path segments with `\`, trimming separators between them.
pub(crate) fn join_win(base: &str, parts: &[&str]) -> PathBuf {
    let mut out = base.trim_end_matches(['\\', '/']).to_string();
    for part in parts {
        out.push('\\');
        out.push_str(part.trim_matches(['\\', '/']));
    }
    PathBuf::from(out)
}

fn override_dir(env: &HashMap<String, String>, var: &str, home: &str, name: &str) -> PathBuf {
    match env.get(var).filter(|v| !v.trim().is_empty()) {
        Some(dir) => PathBuf::from(dir.trim_end_matches(['\\', '/'])),
        None => join_win(home, &[name]),
    }
}

fn path_with(base: PathBuf, parts: &[&str]) -> PathBuf {
    join_win(&base.to_string_lossy(), parts)
}

impl AgentHookTarget {
    pub const VERSION: u32 = 1;
    pub const TIMEOUT_SECONDS: i64 = 10;

    /// `%CLAUDE_CONFIG_DIR%\settings.json`, else `<home>\.claude\settings.json`.
    pub const CLAUDE: AgentHookTarget = AgentHookTarget {
        kind: "claude",
        outer_key: "hooks",
        event_key: "SessionStart",
        grouped: true,
        command_keys: &["command"],
        timeout_key: "timeout",
        root_defaults: &[],
        removes_empty_file: false,
        install_note: None,
    };

    /// `%CODEX_HOME%\hooks.json`, else `<home>\.codex\hooks.json`; the Claude layout.
    pub const CODEX: AgentHookTarget = AgentHookTarget {
        kind: "codex",
        outer_key: "hooks",
        event_key: "SessionStart",
        grouped: true,
        command_keys: &["command"],
        timeout_key: "timeout",
        root_defaults: &[],
        removes_empty_file: false,
        install_note: Some("Codex will ask you to trust this hook the next time it starts."),
    };

    /// `<home>\.gemini\config\hooks.json`, keyed by hook-set name; ours is `atlasterm` → `PreInvocation`.
    pub const ANTIGRAVITY: AgentHookTarget = AgentHookTarget {
        kind: "antigravity",
        outer_key: "atlasterm",
        event_key: "PreInvocation",
        grouped: false,
        command_keys: &["command"],
        timeout_key: "timeout",
        root_defaults: &[],
        removes_empty_file: true,
        install_note: None,
    };

    /// Our own file in Copilot CLI's user hooks dir: `%COPILOT_HOME%\hooks\` or `<home>\.copilot\hooks\`.
    pub const COPILOT: AgentHookTarget = AgentHookTarget {
        kind: "copilot",
        outer_key: "hooks",
        event_key: "sessionStart",
        grouped: false,
        command_keys: &["bash", "powershell"],
        timeout_key: "timeoutSec",
        root_defaults: &[("version", 1)],
        removes_empty_file: true,
        install_note: None,
    };

    /// Every target, in order.
    pub const ALL: [AgentHookTarget; 4] = [Self::CLAUDE, Self::CODEX, Self::ANTIGRAVITY, Self::COPILOT];

    pub fn all() -> &'static [AgentHookTarget] {
        &Self::ALL
    }

    pub fn target(kind: &str) -> Option<AgentHookTarget> {
        Self::ALL.iter().copied().find(|t| t.kind == kind)
    }

    /// The config file holding this target's hook, resolved from `env`.
    pub fn config_path(&self, env: &HashMap<String, String>) -> PathBuf {
        let home = home_dir(env);
        match self.kind {
            "claude" => path_with(
                override_dir(env, "CLAUDE_CONFIG_DIR", &home, ".claude"),
                &["settings.json"],
            ),
            "codex" => path_with(override_dir(env, "CODEX_HOME", &home, ".codex"), &["hooks.json"]),
            "antigravity" => join_win(&home, &[".gemini", "config", "hooks.json"]),
            _ => path_with(
                override_dir(env, "COPILOT_HOME", &home, ".copilot"),
                &["hooks", "atlasterm.json"],
            ),
        }
    }

    /// `--hook-marker atlasterm-integration:<kind>:v`
    pub fn marker_prefix(&self) -> String {
        format!("--hook-marker atlasterm-integration:{}:v", self.kind)
    }

    /// The macOS `/bin/sh` marker prefix: `# atlasterm-integration:<kind> v`.
    pub fn legacy_marker_prefix(&self) -> String {
        format!("# atlasterm-integration:{} v", self.kind)
    }

    /// `--hook-marker atlasterm-integration:<kind>:v1`
    pub fn marker(&self) -> String {
        format!("{}{}", self.marker_prefix(), Self::VERSION)
    }

    /// The `cmd.exe` / bash hook command:
    /// `"<atlas_path>" pane report-agent-session --agent <kind> --stdin-json --hook-marker ...`.
    pub fn command(&self, atlas_path: &Path) -> String {
        format!(
            "\"{}\" pane report-agent-session --agent {} --stdin-json {}",
            atlas_path.display(),
            self.kind,
            self.marker()
        )
    }

    /// The PowerShell form (Copilot's `powershell` key): `& "<atlas_path>" ...`.
    pub fn powershell_command(&self, atlas_path: &Path) -> String {
        format!("& {}", self.command(atlas_path))
    }

    /// The command written under `key`.
    pub fn command_for_key(&self, key: &str, atlas_path: &Path) -> String {
        if key == "powershell" {
            self.powershell_command(atlas_path)
        } else {
            self.command(atlas_path)
        }
    }

    /// `{"type":"command", <command keys>: <cmd>, <timeout key>: 10}`.
    pub fn entry(&self, atlas_path: &Path) -> Value {
        let mut entry = Map::new();
        entry.insert("type".into(), Value::String("command".into()));
        for key in self.command_keys {
            entry.insert((*key).into(), Value::String(self.command_for_key(key, atlas_path)));
        }
        entry.insert(self.timeout_key.into(), Value::from(Self::TIMEOUT_SECONDS));
        Value::Object(entry)
    }

    fn commands<'a>(&self, entry: &'a Value) -> impl Iterator<Item = &'a str> + 'a {
        let keys = self.command_keys;
        let object = entry.as_object();
        keys.iter()
            .filter_map(move |key| object.and_then(|o| o.get(*key)).and_then(Value::as_str))
    }

    /// True when any command key carries this kind's marker (current or legacy form).
    pub fn is_marked(&self, entry: &Value) -> bool {
        let prefix = self.marker_prefix();
        let legacy = self.legacy_marker_prefix();
        self.commands(entry)
            .any(|command| command.contains(&prefix) || command.contains(&legacy))
    }

    /// The `N` after the first marker found in the entry's command keys.
    pub fn marker_version(&self, entry: &Value) -> Option<u32> {
        let prefixes = [self.marker_prefix(), self.legacy_marker_prefix()];
        for command in self.commands(entry) {
            for prefix in &prefixes {
                if let Some(index) = command.find(prefix.as_str()) {
                    let digits: String = command[index + prefix.len()..]
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect();
                    if let Ok(version) = digits.parse() {
                        return Some(version);
                    }
                }
            }
        }
        None
    }

    /// The entry list, flattened out of groups for grouped targets.
    pub fn entries(&self, root: &Map<String, Value>) -> Vec<Value> {
        let Some(list) = root
            .get(self.outer_key)
            .and_then(Value::as_object)
            .and_then(|outer| outer.get(self.event_key))
            .and_then(Value::as_array)
        else {
            return Vec::new();
        };
        if !self.grouped {
            return list.clone();
        }
        list.iter()
            .filter_map(|group| group.get("hooks").and_then(Value::as_array))
            .flatten()
            .cloned()
            .collect()
    }

    pub fn installed_version(&self, root: &Map<String, Value>) -> Option<u32> {
        self.entries(root)
            .iter()
            .find_map(|entry| self.marker_version(entry))
    }

    fn replacing_marked(&self, entries: &[Value], entry: &Value, replaced: &mut bool) -> Vec<Value> {
        let mut updated = Vec::with_capacity(entries.len());
        for existing in entries {
            if self.is_marked(existing) {
                if !*replaced {
                    updated.push(entry.clone());
                    *replaced = true;
                }
            } else {
                updated.push(existing.clone());
            }
        }
        updated
    }

    /// Replaces our marked entry with `entry` (dropping duplicates), or appends it when there is none.
    /// `None` when a container on the way has the wrong type.
    pub fn installing(&self, entry: &Value, root: &Map<String, Value>) -> Option<Map<String, Value>> {
        let mut root = root.clone();
        let mut outer = match root.get(self.outer_key) {
            None => Map::new(),
            Some(Value::Object(o)) => o.clone(),
            Some(_) => return None,
        };
        let mut list = match outer.get(self.event_key) {
            None => Vec::new(),
            Some(Value::Array(a)) => a.clone(),
            Some(_) => return None,
        };

        let mut replaced = false;
        if self.grouped {
            for group in list.iter_mut() {
                let Some(group_map) = group.as_object_mut() else { continue };
                let Some(group_entries) = group_map.get("hooks").and_then(Value::as_array) else {
                    continue;
                };
                if !group_entries.iter().any(|e| self.is_marked(e)) {
                    continue;
                }
                let updated = self.replacing_marked(group_entries, entry, &mut replaced);
                group_map.insert("hooks".into(), Value::Array(updated));
            }
            if !replaced {
                let mut group = Map::new();
                group.insert("hooks".into(), Value::Array(vec![entry.clone()]));
                list.push(Value::Object(group));
            }
        } else {
            list = self.replacing_marked(&list, entry, &mut replaced);
            if !replaced {
                list.push(entry.clone());
            }
        }
        outer.insert(self.event_key.into(), Value::Array(list));
        root.insert(self.outer_key.into(), Value::Object(outer));
        for (key, value) in self.root_defaults {
            if !root.contains_key(*key) {
                root.insert((*key).into(), Value::from(*value));
            }
        }
        Some(root)
    }

    fn refresh_entry(&self, entry: &mut Value, atlas_path: &Path) -> bool {
        if !self.is_marked(entry) {
            return false;
        }
        let Some(map) = entry.as_object_mut() else { return false };
        let mut changed = false;
        for key in self.command_keys {
            let wanted = self.command_for_key(key, atlas_path);
            if map.get(*key).and_then(Value::as_str) != Some(wanted.as_str()) {
                map.insert((*key).into(), Value::String(wanted));
                changed = true;
            }
        }
        changed
    }

    /// Rewrites the command key(s) of every marked entry whose command differs, keeping its other
    /// keys. `None` when nothing changed.
    pub fn refreshing(&self, root: &Map<String, Value>, atlas_path: &Path) -> Option<Map<String, Value>> {
        let mut root = root.clone();
        let mut outer = root.get(self.outer_key)?.as_object()?.clone();
        let mut list = outer.get(self.event_key)?.as_array()?.clone();
        let mut changed = false;
        if self.grouped {
            for group in list.iter_mut() {
                let Some(entries) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                    continue;
                };
                for entry in entries.iter_mut() {
                    changed |= self.refresh_entry(entry, atlas_path);
                }
            }
        } else {
            for entry in list.iter_mut() {
                changed |= self.refresh_entry(entry, atlas_path);
            }
        }
        if !changed {
            return None;
        }
        outer.insert(self.event_key.into(), Value::Array(list));
        root.insert(self.outer_key.into(), Value::Object(outer));
        Some(root)
    }

    /// Removes our entries and prunes the containers they leave empty. `None` when there was no
    /// marked entry.
    pub fn uninstalling(&self, root: &Map<String, Value>) -> Option<Map<String, Value>> {
        let mut root = root.clone();
        let mut outer = root.get(self.outer_key)?.as_object()?.clone();
        let list = outer.get(self.event_key)?.as_array()?.clone();

        let mut removed = false;
        let mut kept = Vec::new();
        if self.grouped {
            for group in list {
                let marked_entries = group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .filter(|entries| entries.iter().any(|e| self.is_marked(e)))
                    .cloned();
                let (Some(entries), Value::Object(mut group_map)) = (marked_entries, group.clone()) else {
                    kept.push(group);
                    continue;
                };
                removed = true;
                let remaining: Vec<Value> = entries.into_iter().filter(|e| !self.is_marked(e)).collect();
                if !remaining.is_empty() {
                    group_map.insert("hooks".into(), Value::Array(remaining));
                    kept.push(Value::Object(group_map));
                }
            }
        } else {
            let before = list.len();
            kept = list.into_iter().filter(|e| !self.is_marked(e)).collect();
            removed = kept.len() != before;
        }
        if !removed {
            return None;
        }

        if kept.is_empty() {
            outer.remove(self.event_key);
        } else {
            outer.insert(self.event_key.into(), Value::Array(kept));
        }
        if outer.is_empty() {
            root.remove(self.outer_key);
        } else {
            root.insert(self.outer_key.into(), Value::Object(outer));
        }
        Some(root)
    }

    /// True when the file holds nothing but our root defaults, so uninstall may delete it.
    pub fn is_empty(&self, root: &Map<String, Value>) -> bool {
        root.keys()
            .all(|key| self.root_defaults.iter().any(|(default, _)| default == key))
    }
}
