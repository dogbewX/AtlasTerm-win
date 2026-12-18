//! Acceptance tests for the LicenseGate modal (spec 10 §1.1, criterion 1).
//!
//! Run with `cargo test -p atlasterm-core --test modals_license_gate`.
//!
//! Contract: `modals::license_gate::LicenseGate` is a pure state machine. `handle(intent)` returns a
//! `LicenseGateOutcome`; `Accept.apply_to(&mut AppConfig)` writes `eula_accepted_version`, and the
//! shell persists it through `ConfigStore::update`. Esc never dismisses the gate.

#[path = "support/prefs.rs"]
mod support;

mod modals_license_gate {
    use crate::support::{config_store, temp_dir};
    use atlasterm_core::config::AppConfig;
    use atlasterm_core::eula::{
        ensure_spawn_allowed, is_eula_accepted, launch_phase, LaunchPhase, EULA_TEXT, EULA_VERSION,
    };
    use atlasterm_core::modals::license_gate::{
        LicenseGate, LicenseGateIntent, LicenseGateOutcome,
    };
    use atlasterm_core::modals::ModalKey;

    fn eula_ok(cfg: &AppConfig) -> bool {
        is_eula_accepted(cfg.eula_accepted_version, &[], None)
    }

    #[test]
    fn fresh_config_is_gated_and_spawns_are_refused() {
        let cfg = AppConfig::default();
        assert!(!eula_ok(&cfg));
        assert_eq!(launch_phase(eula_ok(&cfg), true), LaunchPhase::Eula);
        assert_eq!(launch_phase(eula_ok(&cfg), false), LaunchPhase::Eula);
        assert!(ensure_spawn_allowed(eula_ok(&cfg)).is_err());
    }

    #[test]
    fn gate_shows_the_full_eula_text() {
        let gate = LicenseGate::new(200.0);
        assert_eq!(gate.text(), EULA_TEXT);
        assert!(!gate.is_accepted());
    }

    #[test]
    fn eula_text_scrolls() {
        let mut gate = LicenseGate::new(200.0);
        // Long text in a short viewport must be scrollable.
        gate.set_content_height(5000.0);
        assert!(gate.scroll().can_scroll());
        assert_eq!(gate.scroll().offset(), 0.0);
        let out = gate.handle(LicenseGateIntent::Wheel(-120));
        assert_eq!(out, LicenseGateOutcome::None);
        assert!(
            gate.scroll().offset() > 0.0,
            "wheel down scrolls the agreement"
        );
    }

    #[test]
    fn agree_accepts_and_writes_version_one() {
        let mut gate = LicenseGate::new(200.0);
        let out = gate.handle(LicenseGateIntent::Agree);
        assert_eq!(out, LicenseGateOutcome::Accept);
        assert!(gate.is_accepted());

        let mut cfg = AppConfig::default();
        out.apply_to(&mut cfg);
        assert_eq!(cfg.eula_accepted_version, 1);
        assert_eq!(cfg.eula_accepted_version, EULA_VERSION);
        assert!(eula_ok(&cfg));
        assert!(ensure_spawn_allowed(eula_ok(&cfg)).is_ok());
    }

    #[test]
    fn agree_persists_through_config_store() {
        let dir = temp_dir("modal-eula-agree");
        let store = config_store(&dir.join("config.json"));
        assert_eq!(store.load().eula_accepted_version, 0);

        let mut gate = LicenseGate::new(200.0);
        let out = gate.handle(LicenseGateIntent::Agree);
        store.update(|c| out.apply_to(c)).expect("persist accept");

        let reloaded = config_store(&dir.join("config.json")).load();
        assert_eq!(reloaded.eula_accepted_version, 1);
        let raw = std::fs::read_to_string(dir.join("config.json")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(json["eula_accepted_version"], serde_json::json!(1));
    }

    #[test]
    fn agree_advances_launch_phase() {
        let mut gate = LicenseGate::new(200.0);
        let mut cfg = AppConfig::default();
        gate.handle(LicenseGateIntent::Agree).apply_to(&mut cfg);
        assert_eq!(
            launch_phase(eula_ok(&cfg), true),
            LaunchPhase::DefaultFolder
        );
        assert_eq!(launch_phase(eula_ok(&cfg), false), LaunchPhase::Ready);
    }

    #[test]
    fn quit_yields_quit_and_changes_nothing() {
        let mut gate = LicenseGate::new(200.0);
        let out = gate.handle(LicenseGateIntent::Quit);
        assert_eq!(out, LicenseGateOutcome::Quit);
        assert!(!gate.is_accepted());

        let mut cfg = AppConfig::default();
        out.apply_to(&mut cfg);
        assert_eq!(cfg, AppConfig::default(), "Quit must not persist anything");
        assert!(
            ensure_spawn_allowed(eula_ok(&cfg)).is_err(),
            "Quit leaves spawning blocked (zero ConPTY spawns)"
        );
    }

    #[test]
    fn quit_does_not_write_config_file() {
        let dir = temp_dir("modal-eula-quit");
        let store = config_store(&dir.join("config.json"));
        let mut gate = LicenseGate::new(200.0);
        let out = gate.handle(LicenseGateIntent::Quit);
        store.update(|c| out.apply_to(c)).expect("no-op update");
        assert_eq!(store.load().eula_accepted_version, 0);
    }

    #[test]
    fn escape_is_ignored() {
        let mut gate = LicenseGate::new(200.0);
        let out = gate.handle(LicenseGateIntent::Key(ModalKey::Escape));
        assert_eq!(out, LicenseGateOutcome::None);
        assert!(!gate.is_accepted());
        let out = gate.handle(LicenseGateIntent::Cancel);
        assert_eq!(
            out,
            LicenseGateOutcome::None,
            "Cancel cannot dismiss the gate"
        );
        assert!(!gate.is_accepted());

        let mut cfg = AppConfig::default();
        out.apply_to(&mut cfg);
        assert_eq!(cfg.eula_accepted_version, 0);
    }

    #[test]
    fn spawn_is_err_until_agree() {
        let mut gate = LicenseGate::new(200.0);
        let mut cfg = AppConfig::default();
        for intent in [
            LicenseGateIntent::Key(ModalKey::Escape),
            LicenseGateIntent::Key(ModalKey::Tab),
            LicenseGateIntent::Wheel(-120),
            LicenseGateIntent::Cancel,
        ] {
            gate.handle(intent).apply_to(&mut cfg);
            assert!(ensure_spawn_allowed(eula_ok(&cfg)).is_err());
            assert!(ensure_spawn_allowed(gate.is_accepted()).is_err());
        }
        gate.handle(LicenseGateIntent::Agree).apply_to(&mut cfg);
        assert!(ensure_spawn_allowed(eula_ok(&cfg)).is_ok());
        assert!(ensure_spawn_allowed(gate.is_accepted()).is_ok());
    }
}
