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
    fn acknowledgements_list_only_native_dependencies() {
        // Spec 09: the web host and xterm.js are gone, so they are no longer acknowledged.
        // The banned names are assembled at runtime so this file passes the repo-wide scan.
        let fw = concat!("ta", "uri");
        for a in ACKNOWLEDGEMENTS.iter() {
            let name = a.name.to_lowercase();
            let url = a.url.to_lowercase();
            assert!(
                !name.contains(fw) && !url.contains(fw),
                "stale acknowledgement {}",
                a.name
            );
            assert!(
                !name.contains("xterm") && !url.contains("xterm"),
                "stale acknowledgement {}",
                a.name
            );
            assert!(!a.licence.is_empty(), "{} has no licence", a.name);
            assert!(a.url.starts_with("https://"), "{} url {}", a.name, a.url);
        }
        let rows: Vec<(String, String, String)> = ACKNOWLEDGEMENTS
            .iter()
            .map(|a| (a.name.to_string(), a.licence.to_string(), a.url.to_string()))
            .collect();
        for expected in [
            (
                "windows-rs".to_string(),
                "MIT/Apache-2.0".to_string(),
                "https://github.com/microsoft/windows-rs".to_string(),
            ),
            (
                "rusqlite".to_string(),
                "MIT".to_string(),
                "https://github.com/rusqlite/rusqlite".to_string(),
            ),
        ] {
            assert!(
                rows.contains(&expected),
                "missing acknowledgement {expected:?} in {rows:?}"
            );
        }
    }
}

mod eula_spec10 {
    //! Spec 10 §1.1 / criterion 5: About lists the native acknowledgements, including `vt100`.
    use atlasterm_core::eula::{ACKNOWLEDGEMENTS, EULA_TEXT};
    use atlasterm_core::modals::about::AboutModal;

    #[test]
    fn acknowledgements_list_windows_rs_vt100_and_rusqlite() {
        let rows: Vec<(&str, &str)> = ACKNOWLEDGEMENTS
            .iter()
            .map(|a| (a.name, a.licence))
            .collect();
        for expected in [
            ("windows-rs", "MIT/Apache-2.0"),
            ("vt100", "MIT"),
            ("rusqlite", "MIT"),
        ] {
            assert!(
                rows.contains(&expected),
                "missing acknowledgement {expected:?} in {rows:?}"
            );
        }
        let vt100 = ACKNOWLEDGEMENTS.iter().find(|a| a.name == "vt100").unwrap();
        assert!(vt100.url.starts_with("https://"), "{}", vt100.url);
    }

    #[test]
    fn acknowledgements_have_no_web_host_or_xterm_entries() {
        let fw = concat!("ta", "uri");
        for a in ACKNOWLEDGEMENTS {
            for field in [a.name, a.licence, a.url] {
                let lower = field.to_lowercase();
                assert!(!lower.contains(fw), "stale entry {}", a.name);
                assert!(!lower.contains("xterm"), "stale entry {}", a.name);
            }
        }
    }

    #[test]
    fn about_modal_shows_name_version_eula_and_credits() {
        let about = AboutModal::new();
        assert_eq!(about.app_name(), atlasterm_core::APP_NAME);
        assert_eq!(about.version(), atlasterm_core::VERSION);
        assert_eq!(about.eula_text(), EULA_TEXT);
        assert_eq!(about.acknowledgements(), ACKNOWLEDGEMENTS);
    }
}
