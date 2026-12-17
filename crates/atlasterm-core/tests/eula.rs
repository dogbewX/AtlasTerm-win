//! Acceptance tests for `eula` (spec B.9, criterion 2).
//!
//! Run with `cargo test -p atlasterm-core eula::`.

mod eula {
    use atlasterm_core::eula::{
        ensure_spawn_allowed, is_eula_accepted, launch_phase, LaunchPhase, ACKNOWLEDGEMENTS,
        EULA_TEXT, EULA_VERSION,
    };

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn eula_version_is_one() {
        assert_eq!(EULA_VERSION, 1);
    }

    #[test]
    fn accepted_by_persisted_version() {
        assert!(!is_eula_accepted(0, &[], None));
        assert!(is_eula_accepted(1, &[], None));
        assert!(is_eula_accepted(2, &[], None));
    }

    #[test]
    fn accepted_by_cli_flag() {
        assert!(is_eula_accepted(
            0,
            &args(&["atlasterm.exe", "--accept-eula"]),
            None
        ));
        assert!(!is_eula_accepted(
            0,
            &args(&["atlasterm.exe", "--accept-eula=1"]),
            None
        ));
        assert!(!is_eula_accepted(
            0,
            &args(&["atlasterm.exe", "--other"]),
            None
        ));
    }

    #[test]
    fn accepted_by_env_only_when_exactly_one() {
        assert!(is_eula_accepted(0, &[], Some("1")));
        assert!(!is_eula_accepted(0, &[], Some("0")));
        assert!(!is_eula_accepted(0, &[], Some("")));
        assert!(!is_eula_accepted(0, &[], Some("true")));
        assert!(!is_eula_accepted(0, &[], None));
    }

    #[test]
    fn launch_phase_table() {
        assert_eq!(launch_phase(false, false), LaunchPhase::Eula);
        assert_eq!(launch_phase(false, true), LaunchPhase::Eula);
        assert_eq!(launch_phase(true, true), LaunchPhase::DefaultFolder);
        assert_eq!(launch_phase(true, false), LaunchPhase::Ready);
    }

    #[test]
    fn spawn_blocked_until_accepted() {
        assert_eq!(
            ensure_spawn_allowed(false),
            Err("license agreement not accepted".to_string())
        );
        assert_eq!(ensure_spawn_allowed(true), Ok(()));
    }

    #[test]
    fn eula_text_is_the_suite_agreement() {
        assert!(
            EULA_TEXT.starts_with("# Atlas Suite End User License Agreement"),
            "EULA_TEXT starts with: {:?}",
            &EULA_TEXT[..EULA_TEXT.len().min(80)]
        );
        assert!(EULA_TEXT.contains("EULA version 1"));
        assert!(EULA_TEXT.contains("AtlasTerm"));
        assert!(
            !EULA_TEXT.starts_with('\u{feff}'),
            "asset must be UTF-8 without BOM"
        );
    }

    #[test]
    fn acknowledgements_are_exact() {
        let names: Vec<String> = ACKNOWLEDGEMENTS
            .iter()
            .map(|a| a.name.to_string())
            .collect();
        assert_eq!(names, vec!["xterm.js", "Tauri", "windows-rs", "rusqlite"]);
        let rows: Vec<(String, String, String)> = ACKNOWLEDGEMENTS
            .iter()
            .map(|a| (a.name.to_string(), a.licence.to_string(), a.url.to_string()))
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "xterm.js".into(),
                    "MIT".into(),
                    "https://github.com/xtermjs/xterm.js".into()
                ),
                (
                    "Tauri".into(),
                    "MIT/Apache-2.0".into(),
                    "https://github.com/tauri-apps/tauri".into()
                ),
                (
                    "windows-rs".into(),
                    "MIT/Apache-2.0".into(),
                    "https://github.com/microsoft/windows-rs".into()
                ),
                (
                    "rusqlite".into(),
                    "MIT".into(),
                    "https://github.com/rusqlite/rusqlite".into()
                ),
            ]
        );
    }
}
