//! Durable app preferences stored in `%LOCALAPPDATA%\AtlasTerm\config.json`.
//!
//! Keys are snake_case on disk and over IPC. Unknown keys survive saves through the flattened
//! `extra` map, and [`ConfigStore`] re-reads the file before every write so keys owned by other
//! writers (for example `offered_integrations`) are never lost.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::Path;

use crate::command_log::types::{DEFAULT_OUTPUT_LIMIT_KB, OUTPUT_LIMIT_CHOICES_KB};
use crate::notify::{NotificationStyle, DEFAULT_DELAY_MS, MAX_DELAY_MS};
use crate::theme::AppearanceMode;

pub mod store;
pub mod window_placement;

pub use store::{ConfigPatchError, ConfigStore};
pub use window_placement::{MonitorLayout, ScreenRect, WindowPlacementConfig};

pub const DEFAULT_TERMINAL_THEME: &str = "match";
pub const DEFAULT_FONT_FAMILY: &str = "Cascadia Mono, Consolas, monospace";
pub const DEFAULT_FONT_SIZE: u16 = 13;
pub const MIN_FONT_SIZE: u16 = 9;
pub const MAX_FONT_SIZE: u16 = 28;
pub const DEFAULT_SESSION_HISTORY_DAYS: u32 = 90;
/// Allowed `session_history_days` values; `0` keeps history forever.
pub const SESSION_HISTORY_CHOICES: [u32; 4] = [0, 30, 90, 365];

/// Keys written only by dedicated Rust functions; `apply_patch` rejects them.
pub const RUST_OWNED_KEYS: &[&str] = &[
    "eula_accepted_version",
    "offered_integrations",
    "update_last_check_unix",
    "agent_launch_overrides",
    "window_placement",
];

/// Where a selection copy or middle-click paste goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardTarget {
    Off,
    #[default]
    SelectionBuffer,
    Clipboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RightClickAction {
    #[default]
    ContextMenu,
    Paste,
}

/// Policy for OSC 52 clipboard writes from programs running in a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppClipboardWrite {
    #[default]
    Ask,
    Always,
    Never,
}

/// Mouse preferences (`config.json` `mouse`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MousePreferences {
    pub report_mouse_to_apps: bool,
    pub copy_on_select: ClipboardTarget,
    pub middle_click_paste: ClipboardTarget,
    pub right_click: RightClickAction,
    pub allow_app_clipboard_write: AppClipboardWrite,
    pub warn_on_multiline_paste: bool,
}

impl Default for MousePreferences {
    fn default() -> Self {
        Self {
            report_mouse_to_apps: true,
            copy_on_select: ClipboardTarget::SelectionBuffer,
            middle_click_paste: ClipboardTarget::SelectionBuffer,
            right_click: RightClickAction::ContextMenu,
            allow_app_clipboard_write: AppClipboardWrite::Ask,
            warn_on_multiline_paste: true,
        }
    }
}

/// Every persisted preference. Missing keys take their defaults; unknown keys land in `extra`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default)]
    pub eula_accepted_version: u32,
    #[serde(default)]
    pub default_folder: Option<String>,
    #[serde(default)]
    pub default_shell_id: Option<String>,
    #[serde(default)]
    pub appearance: AppearanceMode,
    #[serde(default = "default_terminal_theme")]
    pub terminal_theme: String,
    #[serde(default = "default_font_family")]
    pub font_family: String,
    #[serde(default = "default_font_size")]
    pub font_size: u16,
    #[serde(default)]
    pub group_sessions_by_folder: bool,
    #[serde(default = "default_true")]
    pub name_new_sessions: bool,
    #[serde(default = "default_true")]
    pub shell_integration: bool,
    #[serde(default = "default_true")]
    pub log_command_output: bool,
    #[serde(default = "default_output_limit_kb")]
    pub command_output_limit_kb: usize,
    #[serde(default = "default_history_days")]
    pub session_history_days: u32,
    #[serde(default)]
    pub mouse: MousePreferences,
    #[serde(default = "default_true")]
    pub update_automatically_check: bool,
    #[serde(default)]
    pub update_skipped_version: Option<String>,
    #[serde(default)]
    pub update_last_check_unix: Option<f64>,
    #[serde(default)]
    pub offered_integrations: Vec<String>,
    #[serde(default)]
    pub agent_launch_overrides: HashMap<String, Vec<String>>,
    #[serde(default = "default_true")]
    pub notify_blocked: bool,
    #[serde(default = "default_true")]
    pub notify_done: bool,
    #[serde(default)]
    pub notification_style: NotificationStyle,
    #[serde(
        default = "default_notify_delay_ms",
        deserialize_with = "deserialize_notify_delay_ms"
    )]
    pub notify_delay_ms: u64,
    #[serde(default = "default_true")]
    pub sound_enabled: bool,
    #[serde(default)]
    pub sound_muted_agents: Vec<String>,
    #[serde(default)]
    pub keep_running_in_tray: bool,
    /// Last main-window bounds; `None` until the window is first moved, resized or closed.
    #[serde(default)]
    pub window_placement: Option<WindowPlacementConfig>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_true() -> bool {
    true
}
fn default_terminal_theme() -> String {
    DEFAULT_TERMINAL_THEME.to_string()
}
fn default_font_family() -> String {
    DEFAULT_FONT_FAMILY.to_string()
}
fn default_font_size() -> u16 {
    DEFAULT_FONT_SIZE
}
fn default_output_limit_kb() -> usize {
    DEFAULT_OUTPUT_LIMIT_KB
}
fn default_history_days() -> u32 {
    DEFAULT_SESSION_HISTORY_DAYS
}
fn default_notify_delay_ms() -> u64 {
    DEFAULT_DELAY_MS
}
/// Clamps `notify_delay_ms` into `0..=MAX_DELAY_MS` on every read.
fn deserialize_notify_delay_ms<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    Ok(u64::deserialize(d)?.min(MAX_DELAY_MS))
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            eula_accepted_version: 0,
            default_folder: None,
            default_shell_id: None,
            appearance: AppearanceMode::System,
            terminal_theme: default_terminal_theme(),
            font_family: default_font_family(),
            font_size: DEFAULT_FONT_SIZE,
            group_sessions_by_folder: false,
            name_new_sessions: true,
            shell_integration: true,
            log_command_output: true,
            command_output_limit_kb: DEFAULT_OUTPUT_LIMIT_KB,
            session_history_days: DEFAULT_SESSION_HISTORY_DAYS,
            mouse: MousePreferences::default(),
            update_automatically_check: true,
            update_skipped_version: None,
            update_last_check_unix: None,
            offered_integrations: Vec::new(),
            agent_launch_overrides: HashMap::new(),
            notify_blocked: true,
            notify_done: true,
            notification_style: NotificationStyle::Auto,
            notify_delay_ms: DEFAULT_DELAY_MS,
            sound_enabled: true,
            sound_muted_agents: Vec::new(),
            keep_running_in_tray: false,
            window_placement: None,
            extra: Map::new(),
        }
    }
}

impl AppConfig {
    /// Clamps and snaps every value into its supported range.
    pub fn normalized(mut self) -> Self {
        self.font_size = self.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        if !OUTPUT_LIMIT_CHOICES_KB.contains(&self.command_output_limit_kb) {
            self.command_output_limit_kb = DEFAULT_OUTPUT_LIMIT_KB;
        }
        if !SESSION_HISTORY_CHOICES.contains(&self.session_history_days) {
            self.session_history_days = DEFAULT_SESSION_HISTORY_DAYS;
        }
        if self.terminal_theme.trim().is_empty() {
            self.terminal_theme = default_terminal_theme();
        }
        if self.font_family.trim().is_empty() {
            self.font_family = default_font_family();
        }
        if self
            .default_folder
            .as_deref()
            .is_some_and(|f| f.trim().is_empty())
        {
            self.default_folder = None;
        }
        self.agent_launch_overrides
            .retain(|_, argv| !argv.is_empty());
        self.notify_delay_ms = self.notify_delay_ms.min(MAX_DELAY_MS);
        self
    }

    /// Decodes a JSON object tolerantly: a key whose value has the wrong type keeps its default
    /// instead of discarding the whole file.
    pub fn from_object(obj: &Map<String, Value>) -> Self {
        if let Ok(cfg) = serde_json::from_value::<AppConfig>(Value::Object(obj.clone())) {
            return cfg;
        }
        let mut accepted = Map::new();
        for (key, value) in obj {
            let mut candidate = accepted.clone();
            candidate.insert(key.clone(), value.clone());
            if serde_json::from_value::<AppConfig>(Value::Object(candidate)).is_ok() {
                accepted.insert(key.clone(), value.clone());
            }
        }
        serde_json::from_value(Value::Object(accepted)).unwrap_or_default()
    }

    /// Keys this struct owns (excluding flattened unknown keys).
    pub fn known_keys() -> Vec<String> {
        match serde_json::to_value(AppConfig::default()) {
            Ok(Value::Object(m)) => m.keys().cloned().collect(),
            _ => Vec::new(),
        }
    }
}

/// Outcome of resolving the saved default folder against the file system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultFolderResolution {
    pub path: String,
    pub is_set: bool,
    pub is_missing: bool,
}

/// Resolves the folder new sessions start in: the saved folder when it exists, else `home`.
pub fn resolve_default_folder(
    cfg: &AppConfig,
    home: &Path,
    dir_exists: &dyn Fn(&Path) -> bool,
) -> DefaultFolderResolution {
    let home_str = home.to_string_lossy().to_string();
    match cfg
        .default_folder
        .as_deref()
        .map(str::trim)
        .filter(|f| !f.is_empty())
    {
        None => DefaultFolderResolution {
            path: home_str,
            is_set: false,
            is_missing: false,
        },
        Some(folder) if dir_exists(Path::new(folder)) => DefaultFolderResolution {
            path: folder.to_string(),
            is_set: true,
            is_missing: false,
        },
        Some(_) => DefaultFolderResolution {
            path: home_str,
            is_set: true,
            is_missing: true,
        },
    }
}

/// Port of macOS `DefaultFolder.needsFirstLaunchPrompt(startedFresh:resolution:)`.
pub fn needs_first_launch_prompt(started_fresh: bool, res: &DefaultFolderResolution) -> bool {
    started_fresh && !res.is_set
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.eula_accepted_version, 0);
        assert_eq!(cfg.appearance, AppearanceMode::System);
        assert_eq!(cfg.terminal_theme, "match");
        assert_eq!(cfg.font_family, "Cascadia Mono, Consolas, monospace");
        assert_eq!(cfg.font_size, 13);
        assert!(!cfg.group_sessions_by_folder);
        assert!(cfg.name_new_sessions && cfg.shell_integration && cfg.log_command_output);
        assert_eq!(cfg.command_output_limit_kb, 32);
        assert_eq!(cfg.session_history_days, 90);
        assert!(cfg.update_automatically_check);
        assert!(cfg.mouse.report_mouse_to_apps);
        assert_eq!(cfg.mouse.allow_app_clipboard_write, AppClipboardWrite::Ask);
    }

    #[test]
    fn serializes_snake_case_keys_and_camel_case_mouse_values() {
        let v = serde_json::to_value(AppConfig::default()).unwrap();
        assert_eq!(v["mouse"]["copy_on_select"], "selectionBuffer");
        assert_eq!(v["mouse"]["right_click"], "contextMenu");
        assert_eq!(v["appearance"], "system");
        assert!(v.get("offered_integrations").is_some());
        assert!(v.get("extra").is_none());
    }

    #[test]
    fn normalization_clamps_and_snaps() {
        let mut cfg = AppConfig {
            font_size: 40,
            command_output_limit_kb: 50,
            session_history_days: 7,
            terminal_theme: "  ".into(),
            font_family: String::new(),
            default_folder: Some(" ".into()),
            ..AppConfig::default()
        };
        cfg.agent_launch_overrides.insert("claude".into(), vec![]);
        let n = cfg.normalized();
        assert_eq!(n.font_size, 28);
        assert_eq!(n.command_output_limit_kb, 32);
        assert_eq!(n.session_history_days, 90);
        assert_eq!(n.terminal_theme, "match");
        assert_eq!(n.font_family, DEFAULT_FONT_FAMILY);
        assert_eq!(n.default_folder, None);
        assert!(n.agent_launch_overrides.is_empty());
        let small = AppConfig {
            font_size: 2,
            ..AppConfig::default()
        };
        assert_eq!(small.normalized().font_size, 9);
    }

    #[test]
    fn wrong_typed_key_keeps_default_and_other_keys() {
        let obj: Map<String, Value> = serde_json::from_str(
            r#"{"font_size":"big","offered_integrations":["claude"],"zzz":1}"#,
        )
        .unwrap();
        let cfg = AppConfig::from_object(&obj);
        assert_eq!(cfg.font_size, 13);
        assert_eq!(cfg.offered_integrations, vec!["claude".to_string()]);
        assert_eq!(cfg.extra.get("zzz"), Some(&Value::from(1)));
    }

    #[test]
    fn notification_prefs_defaults_from_empty_object() {
        let cfg: AppConfig = serde_json::from_str("{}").unwrap();
        assert!(cfg.notify_blocked && cfg.notify_done);
        assert_eq!(cfg.notification_style, NotificationStyle::Auto);
        assert_eq!(cfg.notify_delay_ms, 1500);
        assert!(cfg.sound_enabled);
        assert!(cfg.sound_muted_agents.is_empty());
        assert!(!cfg.keep_running_in_tray);
        assert_eq!(cfg, AppConfig::default());
        let prefs = crate::notify::NotificationPrefs::from(&cfg);
        assert_eq!(prefs, crate::notify::NotificationPrefs::default());
    }

    #[test]
    fn notification_prefs_delay_clamps_to_max() {
        let cfg: AppConfig = serde_json::from_str(r#"{"notify_delay_ms":99999}"#).unwrap();
        assert_eq!(cfg.notify_delay_ms, 10_000);
        let obj: Map<String, Value> =
            serde_json::from_str(r#"{"notify_delay_ms":99999,"notification_style":"system_only"}"#)
                .unwrap();
        let cfg = AppConfig::from_object(&obj);
        assert_eq!(cfg.notify_delay_ms, 10_000);
        assert_eq!(cfg.notification_style, NotificationStyle::SystemOnly);
        assert_eq!(
            crate::notify::NotificationPrefs::from(&cfg).delay_ms,
            10_000
        );
    }

    #[test]
    fn resolve_default_folder_cases_and_prompt_table() {
        let home = Path::new(r"C:\Users\me");
        let exists = |p: &Path| p == Path::new(r"C:\work");

        let unset = resolve_default_folder(&AppConfig::default(), home, &exists);
        assert_eq!(
            unset,
            DefaultFolderResolution {
                path: r"C:\Users\me".into(),
                is_set: false,
                is_missing: false
            }
        );

        let cfg = AppConfig {
            default_folder: Some(r"C:\work".into()),
            ..AppConfig::default()
        };
        let set = resolve_default_folder(&cfg, home, &exists);
        assert_eq!(set.path, r"C:\work");
        assert!(set.is_set && !set.is_missing);

        let cfg = AppConfig {
            default_folder: Some(r"D:\gone".into()),
            ..AppConfig::default()
        };
        let missing = resolve_default_folder(&cfg, home, &exists);
        assert_eq!(missing.path, r"C:\Users\me");
        assert!(missing.is_set && missing.is_missing);

        assert!(needs_first_launch_prompt(true, &unset));
        assert!(!needs_first_launch_prompt(false, &unset));
        assert!(!needs_first_launch_prompt(true, &set));
        assert!(!needs_first_launch_prompt(false, &set));
        assert!(!needs_first_launch_prompt(true, &missing));
    }
}
