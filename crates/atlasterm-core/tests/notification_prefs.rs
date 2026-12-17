//! Acceptance tests for the notification fields on `AppConfig` and
//! `From<&AppConfig> for NotificationPrefs` (spec 05, requirement A.6, criterion 5).
//!
//! Run with `cargo test -p atlasterm-core notification_prefs`.

mod notification_prefs {
    use atlasterm_core::config::AppConfig;
    use atlasterm_core::notify::{NotificationPrefs, NotificationStyle, MAX_DELAY_MS};
    use serde_json::{json, Map, Value};

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().expect("object literal").clone()
    }

    /// How the config store reads `config.json`: tolerant decode, then normalize.
    fn read(v: Value) -> AppConfig {
        AppConfig::from_object(&obj(v)).normalized()
    }

    fn style_str(s: NotificationStyle) -> Value {
        serde_json::to_value(s).unwrap()
    }

    #[test]
    fn notification_prefs_defaults_from_empty_object() {
        let parsed: AppConfig = serde_json::from_str("{}").expect("{} parses");
        for cfg in [parsed.clone().normalized(), read(json!({})), AppConfig::default()] {
            assert!(cfg.notify_blocked);
            assert!(cfg.notify_done);
            assert_eq!(style_str(cfg.notification_style), json!("auto"));
            assert_eq!(cfg.notify_delay_ms, 1500);
            assert!(cfg.sound_enabled);
            assert!(cfg.sound_muted_agents.is_empty());
            assert!(!cfg.keep_running_in_tray);
        }
        // Even without normalization, raw serde defaults apply to missing keys.
        assert!(parsed.notify_blocked);
        assert_eq!(parsed.notify_delay_ms, 1500);
    }

    #[test]
    fn notification_prefs_delay_clamps_to_max_on_read() {
        let cfg = read(json!({ "notify_delay_ms": 99999 }));
        assert_eq!(cfg.notify_delay_ms, 10_000);
        let prefs = NotificationPrefs::from(&cfg);
        assert_eq!(prefs.delay_ms, 10_000);
        assert_eq!(MAX_DELAY_MS, 10_000);

        let cfg = read(json!({ "notify_delay_ms": 0 }));
        assert_eq!(cfg.notify_delay_ms, 0);
        let cfg = read(json!({ "notify_delay_ms": 10000 }));
        assert_eq!(cfg.notify_delay_ms, 10_000);
    }

    #[test]
    fn notification_prefs_from_app_config_maps_fields() {
        let cfg = read(json!({
            "notify_blocked": false,
            "notify_done": true,
            "notification_style": "system_only",
            "notify_delay_ms": 2500,
            "sound_enabled": false,
            "sound_muted_agents": ["claude", "codex"],
            "keep_running_in_tray": true
        }));
        assert!(cfg.keep_running_in_tray);
        let p = NotificationPrefs::from(&cfg);
        assert!(!p.notify_blocked);
        assert!(p.notify_done);
        assert_eq!(style_str(p.style), json!("system_only"));
        assert_eq!(p.delay_ms, 2500);
        assert!(!p.sound_enabled);
        assert_eq!(p.sound_muted_agents, vec!["claude".to_string(), "codex".to_string()]);
    }

    #[test]
    fn notification_prefs_keys_serialize_snake_case() {
        let v = serde_json::to_value(AppConfig::default()).unwrap();
        assert_eq!(v["notify_blocked"], json!(true));
        assert_eq!(v["notify_done"], json!(true));
        assert_eq!(v["notification_style"], json!("auto"));
        assert_eq!(v["notify_delay_ms"], json!(1500));
        assert_eq!(v["sound_enabled"], json!(true));
        assert_eq!(v["sound_muted_agents"], json!([]));
        assert_eq!(v["keep_running_in_tray"], json!(false));
        let keys = AppConfig::known_keys();
        for k in [
            "notify_blocked",
            "notify_done",
            "notification_style",
            "notify_delay_ms",
            "sound_enabled",
            "sound_muted_agents",
            "keep_running_in_tray",
        ] {
            assert!(keys.iter().any(|x| x == k), "known key {k}");
        }
    }

    #[test]
    fn notification_prefs_existing_config_without_keys_still_loads() {
        let cfg = read(json!({
            "eula_accepted_version": 1,
            "font_size": 14,
            "terminal_theme": "match"
        }));
        assert_eq!(cfg.eula_accepted_version, 1);
        assert_eq!(cfg.font_size, 14);
        assert!(cfg.notify_blocked);
        assert_eq!(cfg.notify_delay_ms, 1500);
        assert!(!cfg.keep_running_in_tray);
    }

    #[test]
    fn notification_prefs_bad_style_value_keeps_other_settings() {
        let cfg = read(json!({ "notification_style": "loud", "font_size": 15 }));
        assert_eq!(style_str(cfg.notification_style), json!("auto"));
        assert_eq!(cfg.font_size, 15);
    }
}
