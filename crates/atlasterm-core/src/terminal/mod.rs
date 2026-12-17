//! Platform-agnostic terminal sizing, shell environment, and screen text utilities.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub mod input_encoder;
pub mod selection;
pub mod surface;

pub use input_encoder::{
    encode_key_down, encode_mouse_event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
pub use selection::{GridPos, Selection};
pub use surface::{
    indexed_color, resolve_cell_colors, CellAttrs, CellColor, CursorSnapshot, MouseCaptureState,
    MouseTrackingMode, RenderCell, TerminalSurfaceSnapshot,
};

pub const DEFAULT_COLS: u16 = 80;
pub const DEFAULT_ROWS: u16 = 24;
pub const MIN_COLS: u16 = 2;
pub const MIN_ROWS: u16 = 1;
pub const MAX_COLS: u16 = 1000;
pub const MAX_ROWS: u16 = 500;

/// Supported Windows shell families discoverable for the new-session shell picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShellKind {
    PowerShell7,
    WindowsPowerShell,
    GitBash,
    Wsl,
    Cmd,
    Custom,
}

/// A concrete launchable shell profile shown in the new-session picker and Settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellProfile {
    pub id: String,
    pub name: String,
    pub kind: ShellKind,
    pub executable: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub is_default: bool,
}

/// Validated terminal grid dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PaneSize {
    pub cols: u16,
    pub rows: u16,
}

impl Default for PaneSize {
    fn default() -> Self {
        Self {
            cols: DEFAULT_COLS,
            rows: DEFAULT_ROWS,
        }
    }
}

impl PaneSize {
    pub fn clamped(cols: u16, rows: u16) -> Self {
        Self {
            cols: cols.clamp(MIN_COLS, MAX_COLS),
            rows: rows.clamp(MIN_ROWS, MAX_ROWS),
        }
    }
}

/// Screen text helpers shared by headless VT shadow readers and agent detection.
pub struct ScreenText;

impl ScreenText {
    /// Drops trailing whitespace-only lines and returns the last `count` lines in original order.
    pub fn tail(lines: &[String], count: usize) -> Vec<String> {
        if count == 0 {
            return Vec::new();
        }
        let end = lines
            .iter()
            .rposition(|line| !line.trim().is_empty())
            .map(|idx| idx + 1)
            .unwrap_or(0);
        if end == 0 {
            return Vec::new();
        }
        let start = end.saturating_sub(count);
        lines[start..end].to_vec()
    }
}

/// Returns default launch arguments for a Windows or POSIX shell executable path.
pub fn default_shell_args(shell_path: &str) -> Vec<String> {
    let base = shell_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(shell_path)
        .to_ascii_lowercase();
    let stem = base
        .strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".cmd"))
        .or_else(|| base.strip_suffix(".bat"))
        .unwrap_or(&base);

    match stem {
        "pwsh" | "powershell" => vec!["-NoLogo".to_string()],
        "bash" | "zsh" | "fish" => vec!["-l".to_string()],
        _ => Vec::new(),
    }
}

/// Builds the environment overrides injected into every AtlasTerm ConPTY session.
pub fn build_shell_env(
    pane_id: &str,
    extra: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("TERM".to_string(), "xterm-256color".to_string());
    env.insert("COLORTERM".to_string(), "truecolor".to_string());
    env.insert("ATLASTERM".to_string(), "1".to_string());
    if !pane_id.trim().is_empty() {
        env.insert("ATLASTERM_PANE".to_string(), pane_id.to_string());
    }
    for (k, v) in extra {
        env.insert(k.clone(), v.clone());
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_size_clamps_extremes() {
        assert_eq!(PaneSize::clamped(0, 0), PaneSize { cols: 2, rows: 1 });
        assert_eq!(PaneSize::clamped(120, 40), PaneSize { cols: 120, rows: 40 });
        assert_eq!(PaneSize::clamped(9999, 9999), PaneSize { cols: 1000, rows: 500 });
    }

    #[test]
    fn screen_text_tail_strips_trailing_blank_lines_only() {
        let lines = vec![
            "line 1".to_string(),
            "".to_string(),
            "line 3".to_string(),
            "line 4".to_string(),
            "   ".to_string(),
            "".to_string(),
        ];
        assert_eq!(ScreenText::tail(&lines, 2), vec!["line 3", "line 4"]);
        assert_eq!(ScreenText::tail(&lines, 10), vec!["line 1", "", "line 3", "line 4"]);
        assert!(ScreenText::tail(&lines, 0).is_empty());
        assert!(ScreenText::tail(&["  ".to_string(), "".to_string()], 5).is_empty());
    }

    #[test]
    fn default_shell_args_handles_windows_and_posix_paths() {
        assert_eq!(
            default_shell_args(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
            vec!["-NoLogo"]
        );
        assert_eq!(default_shell_args(r"C:\Program Files\PowerShell\7\pwsh.exe"), vec!["-NoLogo"]);
        assert_eq!(default_shell_args(r"C:\Program Files\Git\bin\bash.exe"), vec!["-l"]);
        assert!(default_shell_args(r"C:\Windows\System32\cmd.exe").is_empty());
        assert!(default_shell_args("wsl.exe").is_empty());
    }

    #[test]
    fn build_shell_env_sets_atlasterm_markers_and_allows_overrides() {
        let mut extra = BTreeMap::new();
        extra.insert("CUSTOM".to_string(), "yes".to_string());
        extra.insert("TERM".to_string(), "xterm-direct".to_string());

        let env = build_shell_env("pane-123", &extra);
        assert_eq!(env.get("ATLASTERM").map(String::as_str), Some("1"));
        assert_eq!(env.get("ATLASTERM_PANE").map(String::as_str), Some("pane-123"));
        assert_eq!(env.get("COLORTERM").map(String::as_str), Some("truecolor"));
        assert_eq!(env.get("CUSTOM").map(String::as_str), Some("yes"));
        assert_eq!(env.get("TERM").map(String::as_str), Some("xterm-direct"));
    }
}
