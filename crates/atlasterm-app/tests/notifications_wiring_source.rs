//! Acceptance criteria 2 and 3 (app-service-tray), plus the tray/lib wiring from requirements
//! 11–16, checked by reading sources (the tray and windows need a running app, which tests must
//! never launch). Wrapped in `mod notifications` so `cargo test -p atlasterm-app notifications`
//! also runs them.

mod notifications {
    use std::path::PathBuf;

    fn crate_src(file: &str) -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src").join(file);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    fn workspace_file(rel: &str) -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    /// Strips `//` line comments so commented-out code cannot satisfy or break a check.
    fn code_only(source: &str) -> String {
        source
            .lines()
            .map(|l| match l.find("//") {
                Some(i) => &l[..i],
                None => l,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    // Criterion 2.
    #[test]
    fn workspace_tauri_dependency_enables_tray_icon_feature() {
        let cargo = workspace_file("Cargo.toml");
        let matches: Vec<&str> = cargo
            .lines()
            .filter(|l| {
                let t = l.trim_start();
                t.starts_with("tauri = { version = \"2\", features = [")
                    && t.split("features = [")
                        .nth(1)
                        .and_then(|rest| rest.split(']').next())
                        .is_some_and(|feats| feats.contains("\"tray-icon\""))
            })
            .collect();
        assert_eq!(matches.len(), 1, "expected one tauri line with tray-icon: {matches:?}");
    }

    // Criterion 3.
    #[test]
    fn api_notification_event_is_gone_from_app_sources() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
        for entry in std::fs::read_dir(&dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).expect("read source");
                assert!(
                    !text.contains("\"api-notification\""),
                    "{} still references \"api-notification\"",
                    path.display()
                );
            }
        }
    }

    // Criterion 3.
    #[test]
    fn api_host_routes_through_notification_service() {
        let api_host = crate_src("api_host.rs");
        assert!(
            api_host.contains("NotificationService") || api_host.contains("notifications"),
            "api_host.rs must route notification.show through NotificationService"
        );
    }

    // Requirement 10/11.
    #[test]
    fn notification_service_emits_toast_event_and_polls_every_250ms() {
        let src = code_only(&crate_src("notifications.rs"));
        assert!(src.contains("\"notification-toast\""), "in-app toast event name");
        assert!(src.contains("250"), "250 ms polling loop");
        assert!(src.contains("fn start"), "NotificationService::start");
        assert!(src.contains("fn stop"), "NotificationService::stop");
        assert!(src.contains("toast_xml"), "system delivery builds toast_xml(..)");
        assert!(src.contains("request_user_attention"), "taskbar flash on Blocked");
        assert!(src.contains("set_title"), "Rust owns the main window title");
        assert!(src.contains("set_tooltip"), "tray tooltip refresh");
        assert!(src.contains("ATLASTERM_DISABLE_SOUND") || {
            let lib = code_only(&crate_src("lib.rs"));
            lib.contains("ATLASTERM_DISABLE_SOUND")
        }, "ATLASTERM_DISABLE_SOUND is read once at startup");
    }

    // Requirement 12.
    #[test]
    fn tray_is_built_with_main_id_and_handles_menu_commands() {
        let src = code_only(&crate_src("tray.rs"));
        assert!(src.contains("TrayIconBuilder::with_id(\"main\")"), "tray id is \"main\"");
        assert!(src.contains("show_menu_on_left_click(false)"));
        assert!(src.contains("default_window_icon"));
        assert!(src.contains("TrayCommand::from_menu_id"), "menu ids parsed by core model");
        assert!(src.contains("tray_left_click"), "left click uses the core decision");
        assert!(src.contains("\"tray-action\""), "UI actions go through tray-action");
        assert!(src.contains("\"newAgent\""));
        assert!(src.contains("\"openSettings\""));
        assert!(src.contains("focus_next_blocked"));
        assert!(src.contains("focus_pane"));
        assert!(src.contains("\"session-updated\""));
        assert!(src.contains(".exit(0)"), "Quit runs RunEvent::Exit cleanup via app.exit(0)");
        assert!(src.contains("unminimize"), "show window = unminimize + show + set_focus");
    }

    // Requirements 13 and 14.
    #[test]
    fn lib_wires_service_tray_aumid_test_command_and_close_to_tray() {
        let lib = code_only(&crate_src("lib.rs"));
        assert!(lib.contains("pub mod notifications"), "notifications module is public");
        assert!(lib.contains("mod tray"), "tray module declared");
        assert!(lib.contains("set_app_user_model_id"), "AUMID set at startup");
        assert!(lib.contains("notification_test"), "notification_test command registered");
        assert!(lib.contains("on_window_event"), "close-to-tray handler");
        assert!(lib.contains("CloseRequested"));
        assert!(lib.contains("prevent_close"));
        assert!(lib.contains("keep_running_in_tray"));

        let exit = lib.find("RunEvent::Exit").expect("RunEvent::Exit handled");
        let tail = &lib[exit..];
        let window = &tail[..tail.len().min(1500)];
        assert!(
            window.contains("notifications.stop()") || window.contains("notifications().stop()"),
            "notifications.stop() runs on RunEvent::Exit"
        );
    }
}
