//! Acceptance criterion 1 (app-service-tray): `cargo test -p atlasterm-app notifications`.
//!
//! All tests live in `mod notifications` so the `notifications` name filter selects them.
//!
//! Contract assumed from the spec (requirement 10):
//!
//! ```text
//! pub trait NotificationSinks: Send + Sync {
//!     fn emit_toast(&self, payload: ToastPayload);
//!     fn show_system(&self, title: &str, body: Option<&str>, pane_id: Option<&str>) -> bool;
//!     fn play_sound(&self, sound: NotificationSound);
//!     fn request_attention(&self);
//! }
//!
//! #[derive(Serialize)] #[serde(rename_all = "camelCase")]
//! pub struct ToastPayload { id, title, body: Option<String>, sound /* "none"|"done"|"request" */,
//!                           pane_id: Option<String>, source: String, created_at_ms: u64 }
//!
//! impl NotificationService {
//!     pub fn new(
//!         sinks: Arc<dyn NotificationSinks>,
//!         prefs: Arc<dyn Fn() -> NotificationPrefs + Send + Sync>,
//!         window_active: Arc<dyn Fn() -> bool + Send + Sync>,
//!         env_disable_sound: Option<String>,
//!     ) -> Self;
//!     pub fn show(&self, title: &str, body: Option<String>, sound: NotificationSound,
//!                 pane_id: Option<String>, source: &str, agent_kind: Option<&str>);
//! }
//! ```
//!
//! The toast payload is inspected through `serde_json` so only its wire shape (the camelCase
//! JSON emitted as the `"notification-toast"` event) is pinned, not its Rust field types.

mod notifications {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use atlasterm_app_lib::notifications::{NotificationService, NotificationSinks, ToastPayload};
    use atlasterm_core::notify::{NotificationPrefs, NotificationSound, NotificationStyle};
    use serde_json::Value;

    #[derive(Debug, Clone, PartialEq)]
    struct SystemCall {
        title: String,
        body: Option<String>,
        pane_id: Option<String>,
    }

    #[derive(Default)]
    struct FakeSinks {
        toasts: Mutex<Vec<Value>>,
        system: Mutex<Vec<SystemCall>>,
        sounds: Mutex<Vec<NotificationSound>>,
        attention: Mutex<usize>,
        system_ok: AtomicBool,
    }

    impl FakeSinks {
        fn new(system_ok: bool) -> Arc<Self> {
            let sinks = Self::default();
            sinks.system_ok.store(system_ok, Ordering::SeqCst);
            Arc::new(sinks)
        }
        fn toasts(&self) -> Vec<Value> {
            self.toasts.lock().unwrap().clone()
        }
        fn system(&self) -> Vec<SystemCall> {
            self.system.lock().unwrap().clone()
        }
        fn sounds(&self) -> Vec<NotificationSound> {
            self.sounds.lock().unwrap().clone()
        }
        fn attention(&self) -> usize {
            *self.attention.lock().unwrap()
        }
    }

    impl NotificationSinks for FakeSinks {
        fn emit_toast(&self, payload: ToastPayload) {
            let json = serde_json::to_value(&payload).expect("ToastPayload serializes");
            self.toasts.lock().unwrap().push(json);
        }
        fn show_system(&self, title: &str, body: Option<&str>, pane_id: Option<&str>) -> bool {
            self.system.lock().unwrap().push(SystemCall {
                title: title.to_string(),
                body: body.map(str::to_string),
                pane_id: pane_id.map(str::to_string),
            });
            self.system_ok.load(Ordering::SeqCst)
        }
        fn play_sound(&self, sound: NotificationSound) {
            self.sounds.lock().unwrap().push(sound);
        }
        fn request_attention(&self) {
            *self.attention.lock().unwrap() += 1;
        }
    }

    fn prefs(style: NotificationStyle) -> NotificationPrefs {
        NotificationPrefs {
            style,
            ..NotificationPrefs::default()
        }
    }

    fn service_with(
        sinks: &Arc<FakeSinks>,
        prefs: NotificationPrefs,
        window_active: bool,
        env_disable_sound: Option<&str>,
    ) -> NotificationService {
        let dyn_sinks: Arc<dyn NotificationSinks> = sinks.clone();
        NotificationService::new(
            dyn_sinks,
            Arc::new(move || prefs.clone()),
            Arc::new(move || window_active),
            env_disable_sound.map(str::to_string),
        )
    }

    fn service(
        sinks: &Arc<FakeSinks>,
        style: NotificationStyle,
        window_active: bool,
    ) -> NotificationService {
        service_with(sinks, prefs(style), window_active, None)
    }

    fn show_cli(svc: &NotificationService, sound: NotificationSound) {
        svc.show(
            "hi",
            Some("test".to_string()),
            sound,
            Some("pane-1".to_string()),
            "cli",
            None,
        );
    }

    // --- routing -------------------------------------------------------------------------

    #[test]
    fn auto_with_inactive_window_uses_only_the_system_channel() {
        let sinks = FakeSinks::new(true);
        show_cli(&service(&sinks, NotificationStyle::Auto, false), NotificationSound::Done);

        assert!(sinks.toasts().is_empty(), "no in-app toast when the window is inactive");
        assert_eq!(
            sinks.system(),
            vec![SystemCall {
                title: "hi".into(),
                body: Some("test".into()),
                pane_id: Some("pane-1".into()),
            }]
        );
        assert_eq!(sinks.sounds(), vec![NotificationSound::Done]);
        assert_eq!(sinks.attention(), 0, "successful system toast needs no attention request");
    }

    #[test]
    fn auto_with_active_window_uses_only_the_in_app_channel() {
        let sinks = FakeSinks::new(true);
        show_cli(&service(&sinks, NotificationStyle::Auto, true), NotificationSound::Done);

        assert_eq!(sinks.toasts().len(), 1);
        assert!(sinks.system().is_empty(), "no system toast when the window is active");
        assert_eq!(sinks.sounds(), vec![NotificationSound::Done]);
        assert_eq!(sinks.attention(), 0);
    }

    #[test]
    fn toast_only_uses_in_app_even_when_inactive() {
        let sinks = FakeSinks::new(true);
        show_cli(&service(&sinks, NotificationStyle::ToastOnly, false), NotificationSound::None);
        assert_eq!(sinks.toasts().len(), 1);
        assert!(sinks.system().is_empty());
    }

    #[test]
    fn system_only_uses_system_even_when_active() {
        let sinks = FakeSinks::new(true);
        show_cli(&service(&sinks, NotificationStyle::SystemOnly, true), NotificationSound::None);
        assert!(sinks.toasts().is_empty());
        assert_eq!(sinks.system().len(), 1);
    }

    #[test]
    fn both_hits_both_channels_and_plays_the_sound_exactly_once() {
        for active in [true, false] {
            let sinks = FakeSinks::new(true);
            show_cli(&service(&sinks, NotificationStyle::Both, active), NotificationSound::Request);

            assert_eq!(sinks.toasts().len(), 1, "active={active}");
            assert_eq!(sinks.system().len(), 1, "active={active}");
            assert_eq!(sinks.sounds(), vec![NotificationSound::Request], "active={active}");
        }
    }

    #[test]
    fn off_hits_neither_channel_and_plays_no_sound() {
        for active in [true, false] {
            let sinks = FakeSinks::new(true);
            show_cli(&service(&sinks, NotificationStyle::Off, active), NotificationSound::Request);

            assert!(sinks.toasts().is_empty(), "active={active}");
            assert!(sinks.system().is_empty(), "active={active}");
            assert!(sinks.sounds().is_empty(), "active={active}");
            assert_eq!(sinks.attention(), 0, "active={active}");
        }
    }

    // --- sound gating --------------------------------------------------------------------

    #[test]
    fn env_disable_sound_plays_no_sound_but_still_delivers() {
        let sinks = FakeSinks::new(true);
        let svc = service_with(&sinks, prefs(NotificationStyle::Both), false, Some("1"));
        show_cli(&svc, NotificationSound::Request);

        assert!(sinks.sounds().is_empty(), "ATLASTERM_DISABLE_SOUND=1 silences cues");
        assert_eq!(sinks.toasts().len(), 1);
        assert_eq!(sinks.system().len(), 1);
    }

    #[test]
    fn env_disable_sound_other_values_keep_sound() {
        let sinks = FakeSinks::new(true);
        let svc = service_with(&sinks, prefs(NotificationStyle::Auto), true, Some("0"));
        show_cli(&svc, NotificationSound::Done);
        assert_eq!(sinks.sounds(), vec![NotificationSound::Done]);
    }

    #[test]
    fn sound_none_is_never_played() {
        let sinks = FakeSinks::new(true);
        show_cli(&service(&sinks, NotificationStyle::Both, true), NotificationSound::None);
        assert!(sinks.sounds().is_empty());
        assert_eq!(sinks.toasts().len(), 1);
    }

    #[test]
    fn sound_disabled_in_prefs_plays_no_sound() {
        let sinks = FakeSinks::new(true);
        let p = NotificationPrefs {
            sound_enabled: false,
            ..prefs(NotificationStyle::Auto)
        };
        show_cli(&service_with(&sinks, p, true, None), NotificationSound::Done);
        assert!(sinks.sounds().is_empty());
        assert_eq!(sinks.toasts().len(), 1);
    }

    #[test]
    fn muted_agent_kind_plays_no_sound_case_insensitively() {
        let sinks = FakeSinks::new(true);
        let p = NotificationPrefs {
            sound_muted_agents: vec!["Claude".to_string()],
            ..prefs(NotificationStyle::Auto)
        };
        let svc = service_with(&sinks, p, true, None);
        svc.show(
            "Claude needs you",
            Some("Main".to_string()),
            NotificationSound::Request,
            Some("pane-1".to_string()),
            "agent",
            Some("claude"),
        );
        assert!(sinks.sounds().is_empty());
        assert_eq!(sinks.toasts().len(), 1);

        svc.show(
            "Codex needs you",
            Some("Main".to_string()),
            NotificationSound::Request,
            Some("pane-2".to_string()),
            "agent",
            Some("codex"),
        );
        assert_eq!(sinks.sounds(), vec![NotificationSound::Request]);
    }

    // --- attention fallback --------------------------------------------------------------

    #[test]
    fn failed_system_toast_with_inactive_window_requests_attention() {
        let sinks = FakeSinks::new(false);
        show_cli(&service(&sinks, NotificationStyle::Auto, false), NotificationSound::Request);

        assert_eq!(sinks.system().len(), 1, "system delivery was attempted");
        assert_eq!(sinks.attention(), 1, "falls back to request_attention");
        assert_eq!(sinks.sounds(), vec![NotificationSound::Request]);
    }

    #[test]
    fn failed_system_toast_with_active_window_does_not_request_attention() {
        let sinks = FakeSinks::new(false);
        show_cli(&service(&sinks, NotificationStyle::SystemOnly, true), NotificationSound::None);
        assert_eq!(sinks.system().len(), 1);
        assert_eq!(sinks.attention(), 0);
    }

    // --- live prefs / window state -------------------------------------------------------

    #[test]
    fn prefs_and_window_state_are_read_on_every_show() {
        let sinks = FakeSinks::new(true);
        let style = Arc::new(Mutex::new(NotificationStyle::Auto));
        let active = Arc::new(AtomicBool::new(true));
        let dyn_sinks: Arc<dyn NotificationSinks> = sinks.clone();
        let style_read = Arc::clone(&style);
        let active_read = Arc::clone(&active);
        let svc = NotificationService::new(
            dyn_sinks,
            Arc::new(move || prefs(*style_read.lock().unwrap())),
            Arc::new(move || active_read.load(Ordering::SeqCst)),
            None,
        );

        show_cli(&svc, NotificationSound::None);
        assert_eq!((sinks.toasts().len(), sinks.system().len()), (1, 0));

        active.store(false, Ordering::SeqCst);
        show_cli(&svc, NotificationSound::None);
        assert_eq!((sinks.toasts().len(), sinks.system().len()), (1, 1));

        *style.lock().unwrap() = NotificationStyle::Off;
        show_cli(&svc, NotificationSound::None);
        assert_eq!((sinks.toasts().len(), sinks.system().len()), (1, 1));
    }

    // --- toast payload shape -------------------------------------------------------------

    #[test]
    fn toast_payload_is_camel_case_with_uuid_id_and_lowercase_sound() {
        let sinks = FakeSinks::new(true);
        let svc = service(&sinks, NotificationStyle::ToastOnly, true);
        svc.show(
            "hi",
            Some("test".to_string()),
            NotificationSound::Request,
            Some("pane-7".to_string()),
            "cli",
            None,
        );
        svc.show("bare", None, NotificationSound::None, None, "settings", None);

        let toasts = sinks.toasts();
        assert_eq!(toasts.len(), 2);
        let first = &toasts[0];
        assert_eq!(first["title"], "hi");
        assert_eq!(first["body"], "test");
        assert_eq!(first["sound"], "request");
        assert_eq!(first["paneId"], "pane-7");
        assert_eq!(first["source"], "cli");
        assert!(first.get("pane_id").is_none(), "keys are camelCase");
        assert!(first.get("created_at_ms").is_none(), "keys are camelCase");

        let created = first["createdAtMs"].as_u64().expect("createdAtMs is a u64");
        assert!(created > 1_600_000_000_000, "createdAtMs is epoch millis, got {created}");

        let id = first["id"].as_str().expect("id is a string");
        let parsed = uuid::Uuid::parse_str(id).expect("id is a uuid");
        assert_eq!(parsed.get_version_num(), 4, "id is a v4 uuid");

        let second = &toasts[1];
        assert_ne!(second["id"], first["id"], "each toast gets a fresh id");
        assert!(second["body"].is_null(), "missing body serializes as null");
        assert!(second["paneId"].is_null(), "missing pane serializes as null");
        assert_eq!(second["sound"], "none");
        assert_eq!(second["source"], "settings");
    }

    #[test]
    fn toast_payload_sound_is_a_lowercase_wire_value_when_gated() {
        // Whether the payload carries the requested or the gated cue is a builder choice; it
        // must still be one of the lowercase wire values.
        let sinks = FakeSinks::new(true);
        let svc = service_with(&sinks, prefs(NotificationStyle::ToastOnly), true, Some("1"));
        show_cli(&svc, NotificationSound::Done);
        let toasts = sinks.toasts();
        assert_eq!(toasts.len(), 1);
        let sound = toasts[0]["sound"].as_str().expect("sound is a string");
        assert!(
            sound == "none" || sound == "done",
            "sound must be a lowercase wire value, got {sound}"
        );
    }
}
