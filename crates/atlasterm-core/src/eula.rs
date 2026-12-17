//! Atlas Suite EULA text, About credits, and the first-run launch gate.

use serde::Serialize;

/// Version of the bundled agreement; `config.json` `eula_accepted_version` must reach it.
pub const EULA_VERSION: u32 = 1;

/// The Atlas Suite End User License Agreement shown at first launch and in About.
pub const EULA_TEXT: &str = include_str!("../assets/eula/atlas-suite-eula.md");

/// CLI flag that accepts the agreement for the current process only (never persisted).
pub const ACCEPT_EULA_ARG: &str = "--accept-eula";
/// Environment variable that accepts the agreement for the current process when set to `1`.
pub const ACCEPT_EULA_ENV: &str = "ATLASTERM_ACCEPT_EULA";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Acknowledgement {
    pub name: &'static str,
    pub licence: &'static str,
    pub url: &'static str,
}

/// Third-party credits listed in About.
pub const ACKNOWLEDGEMENTS: &[Acknowledgement] = &[
    Acknowledgement {
        name: "xterm.js",
        licence: "MIT",
        url: "https://github.com/xtermjs/xterm.js",
    },
    Acknowledgement {
        name: "Tauri",
        licence: "MIT/Apache-2.0",
        url: "https://github.com/tauri-apps/tauri",
    },
    Acknowledgement {
        name: "windows-rs",
        licence: "MIT/Apache-2.0",
        url: "https://github.com/microsoft/windows-rs",
    },
    Acknowledgement {
        name: "rusqlite",
        licence: "MIT",
        url: "https://github.com/rusqlite/rusqlite",
    },
];

/// True when the persisted version is current, or the process was launched with
/// `--accept-eula` or `ATLASTERM_ACCEPT_EULA=1`.
pub fn is_eula_accepted(accepted_version: u32, args: &[String], env_accept: Option<&str>) -> bool {
    accepted_version >= EULA_VERSION
        || args.iter().any(|a| a == ACCEPT_EULA_ARG)
        || env_accept == Some("1")
}

/// Which first-run screen the main window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LaunchPhase {
    Eula,
    DefaultFolder,
    Ready,
}

impl LaunchPhase {
    /// Wire name used by the UI (`eula`, `defaultFolder`, `ready`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Eula => "eula",
            Self::DefaultFolder => "defaultFolder",
            Self::Ready => "ready",
        }
    }
}

pub fn launch_phase(eula_ok: bool, needs_folder_prompt: bool) -> LaunchPhase {
    if !eula_ok {
        LaunchPhase::Eula
    } else if needs_folder_prompt {
        LaunchPhase::DefaultFolder
    } else {
        LaunchPhase::Ready
    }
}

/// Refuses shell spawns until the agreement is accepted.
pub fn ensure_spawn_allowed(eula_ok: bool) -> Result<(), String> {
    if eula_ok {
        Ok(())
    } else {
        Err("license agreement not accepted".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acceptance_rules() {
        let none: Vec<String> = Vec::new();
        let flag = vec!["atlasterm.exe".to_string(), "--accept-eula".to_string()];
        assert!(!is_eula_accepted(0, &none, None));
        assert!(is_eula_accepted(1, &none, None));
        assert!(is_eula_accepted(2, &none, None));
        assert!(is_eula_accepted(0, &flag, None));
        assert!(is_eula_accepted(0, &none, Some("1")));
        assert!(!is_eula_accepted(0, &none, Some("0")));
        assert!(!is_eula_accepted(0, &none, Some("")));
    }

    #[test]
    fn launch_phase_table() {
        assert_eq!(launch_phase(false, false), LaunchPhase::Eula);
        assert_eq!(launch_phase(false, true), LaunchPhase::Eula);
        assert_eq!(launch_phase(true, true), LaunchPhase::DefaultFolder);
        assert_eq!(launch_phase(true, false), LaunchPhase::Ready);
        assert_eq!(LaunchPhase::DefaultFolder.as_str(), "defaultFolder");
    }

    #[test]
    fn spawn_gate() {
        assert_eq!(
            ensure_spawn_allowed(false),
            Err("license agreement not accepted".to_string())
        );
        assert_eq!(ensure_spawn_allowed(true), Ok(()));
    }

    #[test]
    fn eula_text_and_credits() {
        assert!(EULA_TEXT.starts_with("# Atlas Suite End User License Agreement"));
        assert!(EULA_TEXT.contains("EULA version 1"));
        let names: Vec<&str> = ACKNOWLEDGEMENTS.iter().map(|a| a.name).collect();
        assert_eq!(names, ["xterm.js", "Tauri", "windows-rs", "rusqlite"]);
        let windows_rs = &ACKNOWLEDGEMENTS[2];
        assert_eq!(windows_rs.licence, "MIT/Apache-2.0");
        assert_eq!(windows_rs.url, "https://github.com/microsoft/windows-rs");
    }
}
