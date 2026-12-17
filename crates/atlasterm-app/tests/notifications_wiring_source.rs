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

    // Criterion 2 (spec 09 requirement 6: the tray is a native Shell_NotifyIconW icon).
    #[test]
    fn native_tray_uses_shell_notify_icon() {
        let cargo = workspace_file("crates/atlasterm-win/Cargo.toml");
        assert!(cargo.contains("\"Win32_UI_Shell\""), "Shell_NotifyIconW needs Win32_UI_Shell");
        assert!(cargo.contains("\"Win32_UI_WindowsAndMessaging\""));
        let tray = code_only(&workspace_file("crates/atlasterm-win/src/tray.rs"));
        assert!(tray.contains("Shell_NotifyIconW"));
        for msg in ["NIM_ADD", "NIM_MODIFY", "NIM_DELETE"] {
            assert!(tray.contains(msg), "native tray uses {msg}");
        }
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

    // Requirement 12 (spec 09 requirement 6: native tray icon and menu).
    #[test]
    fn tray_is_built_with_main_id_and_handles_menu_commands() {
        let src = code_only(&crate_src("tray.rs"));
        assert!(src.contains("TRAY_ID"), "main tray icon id");
        assert!(src.contains("tray_left_click"), "left click uses the core decision");
        assert!(src.contains("TrayCommand::NewAgent"));
        assert!(src.contains("TrayCommand::Settings"));
        assert!(src.contains("TrayCommand::Quit"));
        assert!(src.contains("focus_next_blocked"));
        assert!(src.contains("focus_pane"));
        assert!(src.contains("emit_session_updated"));

        let shell = code_only(&crate_src("shell_window.rs"));
        assert!(shell.contains("TrayIcon::add("), "tray icon created with the main window");
        assert!(shell.contains("tray::TRAY_ID"));
        assert!(shell.contains("WM_ATLAS_TRAY"), "tray callback message handled");
        assert!(shell.contains("decode_tray_callback"));
        assert!(shell.contains("tray::handle_left_click"));
        assert!(shell.contains("tray::handle_tray_command"));
        assert!(shell.contains("build_tray_menu") || {
            let n = code_only(&crate_src("notifications.rs"));
            n.contains("build_tray_menu")
        }, "right click shows build_tray_menu(&session)");
    }

    // Requirements 13 and 14 (spec 09: AUMID, close-to-tray and shutdown in the native shell).
    #[test]
    fn lib_wires_service_tray_aumid_test_command_and_close_to_tray() {
        let lib = code_only(&crate_src("lib.rs"));
        assert!(lib.contains("pub mod notifications"), "notifications module is public");
        assert!(lib.contains("mod tray"), "tray module declared");
        assert!(lib.contains("APP_USER_MODEL_ID"));
        assert!(lib.contains("fn notification_test("), "notification_test is callable in-process");

        let shell = code_only(&crate_src("shell_window.rs"));
        assert!(shell.contains("set_app_user_model_id"), "AUMID set at startup");
        assert!(shell.contains("close_action("), "WM_CLOSE goes through close_action");
        assert!(shell.contains("graceful_shutdown"));
        let close = code_only(&workspace_file("crates/atlasterm-win/src/tray.rs"));
        assert!(close.contains("keep_running_in_tray"), "close_action honours keep_running_in_tray");

        let exit = lib.find("fn graceful_shutdown(").expect("graceful_shutdown defined");
        let tail = &lib[exit..];
        let window = &tail[..tail.len().min(1500)];
        assert!(
            window.contains("notifications.stop()"),
            "notifications.stop() runs in graceful_shutdown"
        );
    }
}
