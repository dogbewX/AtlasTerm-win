//! Spec 09 acceptance criterion 1: `NativeUiSink` posts one `WM_ATLAS_WAKE` per UI event through
//! a fake `WindowWaker`-style poster, with no real window. Wrapped in `mod native_ui_sink` so
//! `cargo test -p atlasterm-app native_ui_sink` selects these tests.

mod native_ui_sink {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use atlasterm_app_lib::api_host::{NativeUiSink, UiEvent, UiEventSink, WakePoster};
    use atlasterm_app_lib::session_manager::SessionManager;
    use atlasterm_core::git::NoopGitProbe;
    use atlasterm_win::d2d_window::WM_ATLAS_WAKE;

    /// Fake window poster: records the message it would have posted with `PostMessageW`.
    #[derive(Default)]
    struct FakePoster {
        posted: Mutex<Vec<u32>>,
    }

    impl FakePoster {
        fn count(&self) -> usize {
            self.posted.lock().unwrap().len()
        }
    }

    impl WakePoster for FakePoster {
        fn post_wake(&self) -> bool {
            self.posted.lock().unwrap().push(WM_ATLAS_WAKE);
            true
        }
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let dir = std::env::temp_dir()
                .join(format!("atlasterm-native-ui-sink-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sink() -> (Arc<FakePoster>, NativeUiSink) {
        let poster = Arc::new(FakePoster::default());
        let sink = NativeUiSink::new(Arc::clone(&poster) as Arc<dyn WakePoster>);
        (poster, sink)
    }

    #[test]
    fn wm_atlas_wake_is_wm_app_plus_one() {
        assert_eq!(WM_ATLAS_WAKE, 0x8000 + 1);
    }

    #[test]
    fn native_ui_sink_posts_nothing_until_an_event_arrives() {
        let (poster, sink) = sink();
        assert_eq!(poster.count(), 0);
        assert!(sink.drain_events().is_empty());
        assert_eq!(poster.count(), 0, "draining must not post");
    }

    #[test]
    fn native_ui_sink_posts_one_wm_atlas_wake_per_event() {
        let (poster, sink) = sink();
        let dir = TempDir::new();
        let sessions = SessionManager::in_dir(
            dir.0.clone(),
            r"C:\Workspace".to_string(),
            Arc::new(NoopGitProbe),
            Vec::new(),
        );
        let payload = sessions.snapshot();

        sink.emit_registry_changed();
        assert_eq!(poster.count(), 1);
        sink.emit_session_updated(&payload);
        assert_eq!(poster.count(), 2);
        sink.emit_resume_pane_command("w1:p1", "claude --resume abc");
        assert_eq!(poster.count(), 3);

        let posted = poster.posted.lock().unwrap().clone();
        assert!(posted.iter().all(|&m| m == WM_ATLAS_WAKE), "{posted:?}");

        let events = sink.drain_events();
        assert_eq!(events.len(), 3);
        assert!(matches!(events[0], UiEvent::RegistryChanged));
        assert!(matches!(events[1], UiEvent::SessionUpdated(_)));
        assert!(matches!(
            &events[2],
            UiEvent::ResumePaneCommand { pane_id, command }
                if pane_id == "w1:p1" && command == "claude --resume abc"
        ));
        assert!(sink.drain_events().is_empty(), "drain empties the queue");
        assert_eq!(poster.count(), 3, "draining must not post");
    }

    #[test]
    fn native_ui_sink_bare_wake_posts_once_without_queuing() {
        let (poster, sink) = sink();
        assert!(sink.wake());
        assert_eq!(poster.count(), 1);
        assert!(sink.drain_events().is_empty());
    }

    #[test]
    fn native_ui_sink_shares_its_poster_with_background_services() {
        let (poster, sink) = sink();
        let shared = sink.poster();
        assert!(shared.post_wake());
        assert_eq!(poster.count(), 1, "services wake the same window");
    }

    #[test]
    fn native_ui_sink_is_usable_as_a_shared_ui_event_sink_across_threads() {
        let (poster, sink) = sink();
        let sink: Arc<NativeUiSink> = Arc::new(sink);
        let dyn_sink: Arc<dyn UiEventSink> = sink.clone();
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let s = Arc::clone(&dyn_sink);
                std::thread::spawn(move || {
                    for _ in 0..25 {
                        s.emit_registry_changed();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(poster.count(), 100);
        assert_eq!(sink.drain_events().len(), 100);
    }
}
