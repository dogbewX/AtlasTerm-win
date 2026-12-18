//! Windows OS integration layer for AtlasTerm-Win.
//!
//! Implements ConPTY hosting, Win32 process-tree/PEB snapshots, foreground
//! descendant process stop, Named Pipe IPC, Windows path conventions, user
//! `PATH` registration, the native Win32 clipboard, the `HMENU` menu bar and
//! context menus (`menus`), the `Shell_NotifyIconW` tray icon (`tray`), plus the native Win32 +
//! Direct2D/DirectWrite window host and painters (`d2d_window`, `d2d_painter`,
//! `terminal_painter`), IMM32 IME composition placement (`ime`) and main-window placement
//! persistence (`window_placement`).

pub mod clipboard;
pub mod conpty;
#[cfg(windows)]
pub mod d2d_painter;
#[cfg(windows)]
pub mod d2d_window;
pub mod git_probe;
pub mod git_runner;
pub mod http_fetch;
pub mod ime;
pub mod menus;
pub mod path_install;
pub mod pipe_client;
pub mod pipe_server;
pub mod process_stop;
pub mod process_tree;
pub mod shell_ui;
pub mod shells;
pub mod sound;
#[cfg(windows)]
pub mod terminal_painter;
pub mod toast;
pub mod tray;
pub mod window_placement;
pub mod worktree_fs;

use std::path::PathBuf;

/// Returns `%LOCALAPPDATA%\AtlasTerm` (or a fallback under `%USERPROFILE%`).
pub fn data_dir() -> PathBuf {
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        if !local_app_data.trim().is_empty() {
            return PathBuf::from(local_app_data).join("AtlasTerm");
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE") {
        if !home.trim().is_empty() {
            return PathBuf::from(home).join("AppData").join("Local").join("AtlasTerm");
        }
    }
    PathBuf::from(".").join("AtlasTerm")
}

/// Returns the default working directory for new shells (`%USERPROFILE%` when valid).
pub fn default_cwd() -> PathBuf {
    if let Ok(home) = std::env::var("USERPROFILE") {
        let path = PathBuf::from(home.trim());
        if path.is_dir() {
            return path;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Returns the default base folder for managed worktrees:
/// `%USERPROFILE%\.atlasterm\worktrees` (falling back to [`default_cwd`]).
pub fn default_worktrees_dir() -> PathBuf {
    let base = match std::env::var("USERPROFILE") {
        Ok(home) if !home.trim().is_empty() => PathBuf::from(home.trim()),
        _ => default_cwd(),
    };
    base.join(".atlasterm").join("worktrees")
}

/// Returns the default Windows Named Pipe path for local IPC, honouring
/// `ATLASTERM_SOCKET` when set.
pub fn default_pipe_path() -> String {
    if let Ok(custom) = std::env::var("ATLASTERM_SOCKET") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let user = std::env::var("USERNAME")
        .unwrap_or_else(|_| "default".to_string())
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect::<String>();
    format!(r"\\.\pipe\atlasterm-{user}")
}

/// Resolves the preferred interactive Windows shell executable (`pwsh.exe` > `powershell.exe` > `cmd.exe`).
pub fn resolve_default_shell() -> PathBuf {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(';').filter(|d| !d.is_empty()) {
            let pwsh = PathBuf::from(dir).join("pwsh.exe");
            if pwsh.is_file() {
                return pwsh;
            }
        }
    }
    if let Ok(sys_root) = std::env::var("SystemRoot") {
        let win_ps = PathBuf::from(&sys_root)
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        if win_ps.is_file() {
            return win_ps;
        }
        let cmd = PathBuf::from(sys_root).join(r"System32\cmd.exe");
        if cmd.is_file() {
            return cmd;
        }
    }
    PathBuf::from("powershell.exe")
}

/// Serializes tests that spawn child processes: the process-stop test terminates every
/// descendant of the test process, which would otherwise kill siblings' children.
#[cfg(test)]
pub(crate) static CHILD_PROCESS_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(crate) fn lock_child_process_tests() -> std::sync::MutexGuard<'static, ()> {
    CHILD_PROCESS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_path_starts_with_named_pipe_prefix() {
        let pipe = default_pipe_path();
        assert!(pipe.starts_with(r"\\.\pipe\atlasterm-") || std::env::var("ATLASTERM_SOCKET").is_ok());
    }

    #[test]
    fn worktrees_dir_is_under_dot_atlasterm() {
        let dir = default_worktrees_dir();
        assert!(dir.ends_with(r".atlasterm\worktrees"));
    }
}
