//! Native Windows shell discovery (PowerShell 7, Windows PowerShell, Git Bash, WSL distros, CMD).

use atlasterm_core::terminal::{ShellKind, ShellProfile};
use std::path::PathBuf;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Discovers all available interactive shells on this Windows machine in preferred order.
pub fn discover_shells() -> Vec<ShellProfile> {
    let mut profiles = Vec::new();

    if let Some(pwsh) = find_pwsh() {
        profiles.push(ShellProfile {
            id: "pwsh".to_string(),
            name: "PowerShell 7".to_string(),
            kind: ShellKind::PowerShell7,
            executable: pwsh.display().to_string(),
            args: vec!["-NoLogo".to_string()],
            is_default: false,
        });
    }

    if let Some(win_ps) = find_windows_powershell() {
        profiles.push(ShellProfile {
            id: "powershell".to_string(),
            name: "Windows PowerShell".to_string(),
            kind: ShellKind::WindowsPowerShell,
            executable: win_ps.display().to_string(),
            args: vec!["-NoLogo".to_string()],
            is_default: false,
        });
    }

    if let Some(git_bash) = find_git_bash() {
        profiles.push(ShellProfile {
            id: "git-bash".to_string(),
            name: "Git Bash".to_string(),
            kind: ShellKind::GitBash,
            executable: git_bash.display().to_string(),
            args: vec!["--login".to_string(), "-i".to_string()],
            is_default: false,
        });
    }

    if let Some(wsl) = find_wsl() {
        let distros = discover_wsl_distros(&wsl);
        for distro in distros {
            let slug: String = distro
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .collect();
            profiles.push(ShellProfile {
                id: format!("wsl-{slug}"),
                name: format!("WSL ({distro})"),
                kind: ShellKind::Wsl,
                executable: wsl.display().to_string(),
                args: vec!["-d".to_string(), distro],
                is_default: false,
            });
        }
    }

    if let Some(cmd) = find_cmd() {
        profiles.push(ShellProfile {
            id: "cmd".to_string(),
            name: "Command Prompt".to_string(),
            kind: ShellKind::Cmd,
            executable: cmd.display().to_string(),
            args: Vec::new(),
            is_default: false,
        });
    }

    if let Some(first) = profiles.first_mut() {
        first.is_default = true;
    }

    profiles
}

fn find_in_path(exe_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var("PATH").ok()?;
    for dir in path_var.split(';').filter(|d| !d.trim().is_empty()) {
        let candidate = PathBuf::from(dir.trim()).join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_pwsh() -> Option<PathBuf> {
    if let Some(p) = find_in_path("pwsh.exe") {
        return Some(p);
    }
    let mut candidates = Vec::new();
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join(r"PowerShell\7\pwsh.exe"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join(r"Microsoft\WindowsApps\pwsh.exe"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn find_windows_powershell() -> Option<PathBuf> {
    if let Ok(sys_root) = std::env::var("SystemRoot") {
        let path = PathBuf::from(sys_root)
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        if path.is_file() {
            return Some(path);
        }
    }
    find_in_path("powershell.exe")
}

fn find_git_bash() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(PathBuf::from(&pf).join(r"Git\bin\bash.exe"));
        candidates.push(PathBuf::from(pf).join(r"Git\usr\bin\bash.exe"));
    }
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(&pf86).join(r"Git\bin\bash.exe"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join(r"Programs\Git\bin\bash.exe"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn find_wsl() -> Option<PathBuf> {
    if let Ok(sys_root) = std::env::var("SystemRoot") {
        let path = PathBuf::from(sys_root).join(r"System32\wsl.exe");
        if path.is_file() {
            return Some(path);
        }
    }
    find_in_path("wsl.exe")
}

fn find_cmd() -> Option<PathBuf> {
    if let Ok(sys_root) = std::env::var("SystemRoot") {
        let path = PathBuf::from(sys_root).join(r"System32\cmd.exe");
        if path.is_file() {
            return Some(path);
        }
    }
    find_in_path("cmd.exe")
}

fn discover_wsl_distros(wsl_exe: &PathBuf) -> Vec<String> {
    let mut cmd = Command::new(wsl_exe);
    cmd.args(["-l", "-q"]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let Ok(output) = cmd.output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_wsl_distro_list(&output.stdout)
}

/// Parses `wsl -l -q` output (UTF-16LE on Windows, or UTF-8) and excludes internal Docker distros.
pub fn parse_wsl_distro_list(raw: &[u8]) -> Vec<String> {
    let text = if raw.len() >= 2 && (raw.starts_with(&[0xFF, 0xFE]) || raw[1] == 0) {
        let start = if raw.starts_with(&[0xFF, 0xFE]) { 2 } else { 0 };
        let u16s: Vec<u16> = raw[start..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        String::from_utf16_lossy(&u16s)
    } else {
        String::from_utf8_lossy(raw).into_owned()
    };

    text.lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\0' || c == '\u{feff}'))
        .filter(|name| !name.is_empty())
        .filter(|name| {
            let lower = name.to_ascii_lowercase();
            lower != "docker-desktop" && lower != "docker-desktop-data"
        })
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_utf16le_wsl_distros_and_filters_docker_desktop() {
        let sample = "docker-desktop\r\nUbuntu\r\ndocker-desktop-data\r\nDebian\r\n";
        let utf16: Vec<u8> = sample
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(parse_wsl_distro_list(&utf16), vec!["Ubuntu", "Debian"]);
    }

    #[test]
    fn discovers_at_least_powershell_and_cmd_on_windows() {
        let shells = discover_shells();
        assert!(!shells.is_empty());
        assert!(shells.iter().any(|s| s.kind == ShellKind::WindowsPowerShell));
        assert!(shells.iter().any(|s| s.kind == ShellKind::Cmd));
        assert_eq!(shells.iter().filter(|s| s.is_default).count(), 1);
    }
}
