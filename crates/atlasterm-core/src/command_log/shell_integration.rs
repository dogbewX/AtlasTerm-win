//! Embedded shell integration shims for PowerShell 5.1/7+, Git Bash, and WSL shells (spec 27 §A).

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const POWERSHELL_SNIPPET: &str =
    include_str!("../../assets/shell-integration/atlasterm.ps1");
pub const BASH_SNIPPET: &str =
    include_str!("../../assets/shell-integration/atlasterm.bash");
pub const ZSH_SNIPPET: &str =
    include_str!("../../assets/shell-integration/atlasterm.zsh");
pub const FISH_SNIPPET: &str =
    include_str!("../../assets/shell-integration/atlasterm.fish");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationShellKind {
    PowerShell,
    Bash,
    Zsh,
    Fish,
    Unsupported,
}

impl IntegrationShellKind {
    pub fn detect(shell_path: &str) -> Self {
        let leaf = shell_path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(shell_path)
            .to_ascii_lowercase();
        let stem = leaf
            .strip_suffix(".exe")
            .or_else(|| leaf.strip_suffix(".cmd"))
            .or_else(|| leaf.strip_suffix(".bat"))
            .unwrap_or(&leaf);

        match stem {
            "pwsh" | "powershell" => Self::PowerShell,
            "bash" => Self::Bash,
            "zsh" => Self::Zsh,
            "fish" => Self::Fish,
            _ => Self::Unsupported,
        }
    }

    pub fn snippet(self) -> Option<&'static str> {
        match self {
            Self::PowerShell => Some(POWERSHELL_SNIPPET),
            Self::Bash => Some(BASH_SNIPPET),
            Self::Zsh => Some(ZSH_SNIPPET),
            Self::Fish => Some(FISH_SNIPPET),
            Self::Unsupported => None,
        }
    }
}

/// Paths of materialized shell integration scripts under `%LOCALAPPDATA%\AtlasTerm\shell-integration`.
#[derive(Debug, Clone)]
pub struct MaterializedShims {
    pub dir: PathBuf,
    pub powershell: PathBuf,
    pub bash: PathBuf,
    pub bash_rcfile: PathBuf,
    pub zsh: PathBuf,
    pub fish: PathBuf,
}

pub struct ShellIntegration;

impl ShellIntegration {
    /// Writes all shell integration snippets to `dir` so spawned shells can source them.
    pub fn materialize(dir: &Path) -> io::Result<MaterializedShims> {
        fs::create_dir_all(dir)?;
        let powershell = dir.join("atlasterm.ps1");
        let bash = dir.join("atlasterm.bash");
        let bash_rcfile = dir.join("bash-rcfile.sh");
        let zsh = dir.join("atlasterm.zsh");
        let fish = dir.join("atlasterm.fish");

        fs::write(&powershell, POWERSHELL_SNIPPET)?;
        fs::write(&bash, BASH_SNIPPET)?;
        fs::write(&zsh, ZSH_SNIPPET)?;
        fs::write(&fish, FISH_SNIPPET)?;

        let bash_posix = to_posix_path(&bash);
        let rcfile_contents = format!(
            "# AtlasTerm Git Bash rcfile wrapper\n\
             [ -f /etc/profile ] && . /etc/profile\n\
             if [ -f \"$HOME/.bash_profile\" ]; then\n\
               . \"$HOME/.bash_profile\"\n\
             elif [ -f \"$HOME/.bashrc\" ]; then\n\
               . \"$HOME/.bashrc\"\n\
             fi\n\
             . \"{}\"\n",
            bash_posix.replace('"', "\\\"")
        );
        fs::write(&bash_rcfile, rcfile_contents)?;

        Ok(MaterializedShims {
            dir: dir.to_path_buf(),
            powershell,
            bash,
            bash_rcfile,
            zsh,
            fish,
        })
    }

    /// Computes launch arguments that inject shell integration for interactive PowerShell
    /// and Git Bash sessions without disturbing non-interactive commands or nested shells.
    pub fn wrap_launch_args(
        shell_path: &str,
        existing_args: Option<Vec<String>>,
        shims: &MaterializedShims,
        env: &BTreeMap<String, String>,
    ) -> Option<Vec<String>> {
        if env
            .get("ATLASTERM_SHELL_INTEGRATION")
            .is_some_and(|v| !v.is_empty())
        {
            return existing_args;
        }

        let kind = IntegrationShellKind::detect(shell_path);
        match kind {
            IntegrationShellKind::PowerShell => {
                let args = existing_args.as_deref().unwrap_or(&[]);
                let has_explicit_command = args.iter().any(|a| {
                    let lower = a.to_ascii_lowercase();
                    matches!(
                        lower.as_str(),
                        "-c" | "-command" | "-f" | "-file" | "-e" | "-encodedcommand" | "-ec"
                    )
                });
                if has_explicit_command {
                    return existing_args;
                }
                let ps_path = shims
                    .powershell
                    .to_string_lossy()
                    .replace('\'', "''");
                Some(vec![
                    "-NoLogo".to_string(),
                    "-NoExit".to_string(),
                    "-Command".to_string(),
                    format!("if (Test-Path '{ps_path}') {{ . '{ps_path}' }}"),
                ])
            }
            IntegrationShellKind::Bash => {
                let args = existing_args.as_deref().unwrap_or(&[]);
                let is_plain_interactive = args.is_empty()
                    || args.iter().all(|a| {
                        matches!(a.as_str(), "--login" | "-l" | "-i" | "--interactive")
                    });
                if !is_plain_interactive {
                    return existing_args;
                }
                Some(vec![
                    "--rcfile".to_string(),
                    to_posix_path(&shims.bash_rcfile),
                    "-i".to_string(),
                ])
            }
            _ => existing_args,
        }
    }
}

fn to_posix_path(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = &raw[2..];
        format!("/{drive}{rest}")
    } else {
        raw
    }
}
