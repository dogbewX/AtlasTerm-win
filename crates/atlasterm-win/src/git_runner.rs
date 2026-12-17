//! Runs `git.exe` for core's [`CommandRunner`] without ever flashing a console window.

use atlasterm_core::git::{CommandOutput, CommandRunner};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// `CREATE_NO_WINDOW` process creation flag: no console window for the child.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Spawns `git.exe` resolved from `PATH` with `CREATE_NO_WINDOW` and
/// `GIT_TERMINAL_PROMPT=0`, decoding output as lossy UTF-8.
#[derive(Debug, Clone, Default)]
pub struct WindowsGitRunner {
    git: Option<PathBuf>,
}

impl WindowsGitRunner {
    /// Resolves `git.exe` from `PATH` once.
    pub fn new() -> Self {
        Self { git: find_git() }
    }

    /// Uses an explicit `git.exe` path.
    pub fn with_git_path(path: impl Into<PathBuf>) -> Self {
        Self {
            git: Some(path.into()),
        }
    }

    /// The resolved `git.exe` path, or `None` when git is not on `PATH`.
    pub fn git_path(&self) -> Option<&Path> {
        self.git.as_deref()
    }
}

impl CommandRunner for WindowsGitRunner {
    fn run(&self, cwd: &Path, args: &[&str]) -> std::io::Result<CommandOutput> {
        let git = match &self.git {
            Some(path) => path.clone(),
            None => find_git().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "git.exe not found on PATH")
            })?,
        };
        let mut cmd = Command::new(git);
        cmd.args(args)
            .current_dir(cwd)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let output = cmd.output()?;
        Ok(CommandOutput {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// Finds `git.exe` (or `git` off Windows) in the `;`-delimited `PATH`.
pub fn find_git() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let exe = if cfg!(windows) { "git.exe" } else { "git" };
    std::env::split_paths(&path_var)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(exe))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_git_or_reports_not_found() {
        let runner = WindowsGitRunner::new();
        let cwd = std::env::temp_dir();
        match runner.git_path() {
            Some(_) => {
                let out = runner.run(&cwd, &["--version"]).expect("run git");
                assert!(out.success());
                assert!(out.stdout.starts_with("git version"));
            }
            None => {
                let err = runner.run(&cwd, &["--version"]).unwrap_err();
                assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
            }
        }
    }
}
