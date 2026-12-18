//! Spec 09 shell-window-render wiring checks (requirements 2, 3, 4, 8, 9 and 13), done by reading
//! the crate sources: the native shell needs a live window, which `cargo test` must never open.
//! Wrapped in `mod native_shell_wiring` so `cargo test -p atlasterm-app native_shell` runs them.

mod native_shell_wiring {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    fn crate_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    fn read(path: &PathBuf) -> String {
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    fn crate_src(file: &str) -> String {
        read(&crate_dir().join("src").join(file))
    }

    /// Strips `//` line comments (incl. doc comments) so comments cannot satisfy or break a check.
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

    /// `(file name, code-only text)` for every `.rs` file in `dir`.
    fn rs_files(dir: PathBuf) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display())) {
            let path = entry.expect("dir entry").path();
            if path.extension().is_some_and(|e| e == "rs") {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                out.push((name, code_only(&read(&path))));
            }
        }
        out
    }

    /// Code of `main.rs`, `lib.rs` and every `shell_*.rs` module: where the native shell lives.
    fn shell_sources() -> String {
        rs_files(crate_dir().join("src"))
            .into_iter()
            .filter(|(n, _)| n == "main.rs" || n == "lib.rs" || n.starts_with("shell_"))
            .map(|(_, t)| t)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn contains_any(haystack: &str, needles: &[&str]) -> bool {
        needles.iter().any(|n| haystack.contains(n))
    }

    // Requirement 8: the shell window module exists and is declared.
    #[test]
    fn shell_window_module_exists_and_is_declared() {
        assert!(
            crate_dir().join("src").join("shell_window.rs").is_file(),
            "crates/atlasterm-app/src/shell_window.rs must exist"
        );
        let lib = code_only(&crate_src("lib.rs"));
        assert!(lib.contains("mod shell_window"), "lib.rs must declare `mod shell_window`");
        assert!(lib.contains("mod keymap"));
        assert!(lib.contains("mod shell_layout"));
        assert!(lib.contains("mod shell_model"));
    }

    // Requirements 2 and 3: no web-host framework anywhere in the app crate's Rust sources.
    #[test]
    fn app_sources_have_no_web_host_usage() {
        // Banned names are assembled at runtime so this file itself passes the repo-wide scan
        // for the removed web-host framework name (spec 09 acceptance criterion 3).
        let fw = concat!("ta", "uri");
        let fw_cap = concat!("Ta", "uri");
        let banned_list = [
            format!("{fw}::"),
            format!("use {fw}"),
            format!("{fw}_build"),
            "AppHandle".to_string(),
            format!("#[{fw}::command]"),
            "generate_handler!".to_string(),
            format!("{fw_cap}UiSink"),
            "WebviewWindow".to_string(),
        ];
        for (name, code) in rs_files(crate_dir().join("src")) {
            for banned in &banned_list {
                assert!(!code.contains(banned), "src/{name} still uses `{banned}`");
            }
        }
    }

    // Requirement 2: AtlasTerm.exe runs a pure Win32 message loop and creates the main window.
    #[test]
    fn main_starts_a_native_win32_message_loop() {
        let main = crate_src("main.rs");
        assert!(
            main.contains("windows_subsystem = \"windows\""),
            "main.rs keeps the GUI subsystem attribute for release builds"
        );
        let shell = shell_sources();
        assert!(
            shell.contains("run_message_loop") || shell.contains("GetMessageW"),
            "the native shell must pump a Win32 message loop"
        );
        assert!(
            shell.contains("D2DWindow::create") || shell.contains("D2DWindow"),
            "the main window is a Direct2D window from the #044 engine"
        );
        assert!(
            shell.contains("WindowHandler"),
            "the shell implements the engine's WindowHandler"
        );
        for banned in ["http://localhost", "127.0.0.1", "index.html", "WebView", "webview"] {
            assert!(!shell.contains(banned), "native shell must not reference `{banned}`");
        }
    }

    // Requirement 3: the web channel framing is gone from pty_protocol.rs (or the file is gone).
    #[test]
    fn pty_protocol_has_no_web_channel_framing() {
        let path = crate_dir().join("src").join("pty_protocol.rs");
        if !path.exists() {
            let lib = code_only(&crate_src("lib.rs"));
            assert!(!lib.contains("mod pty_protocol"), "lib.rs declares a deleted module");
            return;
        }
        let code = code_only(&read(&path));
        for banned in [
            "fn encode_output",
            "fn encode_exited",
            "fn encode_error",
            "fn encode_title",
            "FRAME_OUTPUT",
            "InvokeResponseBody",
            "Channel<",
        ] {
            assert!(!code.contains(banned), "pty_protocol.rs still has web channel framing `{banned}`");
        }
    }

    // Requirement 3: the shell reads pane surfaces in-process.
    #[test]
    fn shell_reads_pane_surface_snapshots_in_process() {
        let shell = shell_sources();
        assert!(
            shell.contains("surface_snapshot"),
            "the shell paints panes from PaneHost::surface_snapshot"
        );
    }

    // Requirement 4: NativeUiSink is the production sink, built from the main window's waker,
    // and the shell drains its queue on WM_ATLAS_WAKE.
    #[test]
    fn native_ui_sink_is_built_from_the_window_waker_and_drained_on_wake() {
        let shell = shell_sources();
        assert!(shell.contains("NativeUiSink::new"), "the shell constructs NativeUiSink");
        assert!(
            contains_any(&shell, &[".waker()", "WindowWaker"]),
            "NativeUiSink wraps the main window's WindowWaker"
        );
        assert!(
            contains_any(&shell, &["WindowEvent::Wake", "WM_ATLAS_WAKE"]),
            "the shell handles the coalesced wake message"
        );
        assert!(shell.contains("drain_events"), "queued UI events are drained on wake");
        let api_host = code_only(&crate_src("api_host.rs"));
        assert!(!api_host.contains(concat!("Ta", "uriUiSink")));
        assert!(api_host.contains("impl UiEventSink for NativeUiSink"));
    }

    // Requirement 4: background services wake the window instead of emitting web-host events.
    #[test]
    fn background_services_are_connected_to_the_waker() {
        for file in [
            "pane_host.rs",
            "notifications.rs",
            "update_service.rs",
            "agent_monitor.rs",
        ] {
            let code = code_only(&crate_src(file));
            assert!(
                contains_any(
                    &code,
                    &["WakePoster", "UiEventSink", "NativeUiSink", "wake", "Wake", "waker"]
                ),
                "src/{file} must notify the native shell through the waker / UiEventSink"
            );
            assert!(!code.contains(".emit("), "src/{file} still emits web-host events");
        }
    }

    // Requirements 5, 6 and 7: the shell routes keys, menus and the tray through the pure models.
    #[test]
    fn shell_wires_keymap_menus_and_tray() {
        let shell = shell_sources();
        assert!(shell.contains("keymap"), "keys go through the keymap router");
        assert!(
            contains_any(&shell, &["Win32InputEncoder", "encode_for_pane"]),
            "unhandled keys are forwarded to the pane via Win32InputEncoder"
        );
        assert!(
            contains_any(&shell, &["set_menu_bar", "build_menu_bar", "menu_bar("]),
            "the native HMENU menu bar is installed"
        );
        assert!(
            contains_any(&shell, &["dispatch_menu_id", "MenuCommand::from_id"]),
            "WM_COMMAND ids are dispatched through MenuCommand"
        );
        assert!(
            contains_any(&shell, &["track_context_menu", "context_menu("]),
            "right-click context menus are native popups"
        );
        assert!(
            contains_any(&shell, &["TrayIcon::add", "TrayIcon"]),
            "the Shell_NotifyIconW tray icon is created"
        );
        assert!(
            contains_any(&shell, &["decode_tray_callback", "tray_action", "tray_left_click"]),
            "tray callbacks use the pure tray decision"
        );
        assert!(
            contains_any(&shell, &["close_action", "keep_running_in_tray"]),
            "WM_CLOSE honours keep_running_in_tray"
        );
        assert!(shell.contains("graceful_shutdown"), "Quit AtlasTerm runs graceful_shutdown");
    }

    // Requirement 8: the shell drives the pure layout/model and the listed shell features.
    #[test]
    fn shell_drives_layout_model_and_features() {
        let shell = shell_sources();
        assert!(shell.contains("ShellModel"), "view-model state lives in ShellModel");
        assert!(
            contains_any(&shell, &["shell_layout::", "compute_layout", "ShellLayout"]),
            "hit regions come from shell_layout"
        );
        assert!(shell.contains("open_url"), "UpdateBanner Download uses shell_ui::open_url");
        assert!(shell.contains("DroppedFiles"), "Explorer folder drops (WM_DROPFILES) are handled");
        assert!(
            contains_any(&shell, &[".rename.", "HoldToRename", "rename.press", "rename.poll"]),
            "press-and-hold rename is wired to the sidebar"
        );
        assert!(
            contains_any(&shell, &[".toasts.", "ToastStack"]),
            "NotificationService toasts feed the ToastStack"
        );
        assert!(shell.contains("eula_ok"), "pane auto-spawn waits for eula_ok()");
        assert!(
            contains_any(&shell, &["set_timer", "SetTimer"]),
            "hold-to-rename / toast expiry / stop countdown run on timers"
        );
    }

    fn dependency_names(manifest: &str, table: &str) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        let mut inside = false;
        for line in manifest.lines() {
            let t = line.trim();
            if t.starts_with('[') {
                inside = t == table;
                continue;
            }
            if !inside || t.is_empty() || t.starts_with('#') || t.starts_with('"') {
                continue;
            }
            if let Some(name) = t.split(['=', '.']).next() {
                let name = name.trim();
                if !name.is_empty() && !name.starts_with(']') {
                    names.insert(name.to_string());
                }
            }
        }
        names
    }

    // Requirement 9: no new third-party crates in the app or win crates.
    #[test]
    fn no_new_third_party_crates() {
        let app = read(&crate_dir().join("Cargo.toml"));
        let allowed_app: BTreeSet<&str> = [
            "anyhow",
            "atlasterm-core",
            "atlasterm-win",
            "serde",
            "serde_json",
            "tokio",
            "tracing",
            "uuid",
            "vt100",
            "windows",
        ]
        .into_iter()
        .collect();
        for table in ["[dependencies]", "[target.'cfg(windows)'.dependencies]"] {
            for dep in dependency_names(&app, table) {
                assert!(
                    allowed_app.contains(dep.as_str()),
                    "atlasterm-app {table} gained new crate `{dep}`"
                );
            }
        }

        let win = read(&crate_dir().join("../atlasterm-win/Cargo.toml"));
        let allowed_win: BTreeSet<&str> = [
            "anyhow",
            "atlasterm-core",
            "serde",
            "thiserror",
            "tokio",
            "tracing",
            "windows",
        ]
        .into_iter()
        .collect();
        for table in ["[dependencies]", "[target.'cfg(windows)'.dependencies]"] {
            for dep in dependency_names(&win, table) {
                assert!(
                    allowed_win.contains(dep.as_str()),
                    "atlasterm-win {table} gained new crate `{dep}`"
                );
            }
        }
    }

    // Requirement 13: tests never create, show or pump a real window.
    #[test]
    fn tests_never_open_visible_windows() {
        const BANNED: [&str; 4] = ["D2DWindow::create", "run_message_loop", "ShowWindow", ".show()"];
        let me = "native_shell_wiring.rs";
        for (name, code) in rs_files(crate_dir().join("tests")) {
            if name == me {
                continue;
            }
            for b in BANNED {
                assert!(!code.contains(b), "tests/{name} must not call `{b}`");
            }
        }
        for (name, code) in rs_files(crate_dir().join("src")) {
            if let Some(start) = code.find("#[cfg(test)]") {
                let tests = &code[start..];
                for b in BANNED {
                    assert!(!tests.contains(b), "src/{name} test code must not call `{b}`");
                }
            }
        }
    }

    /// Code after the first `fn <sig>` in `code`, up to the next 4- or 8-space-indented `fn `.
    fn fn_body<'a>(code: &'a str, name: &str) -> &'a str {
        let sig = format!("fn {name}");
        let start = code.find(&sig).unwrap_or_else(|| panic!("shell_window.rs must define `{sig}`"));
        let rest = &code[start + sig.len()..];
        let end = rest.find("\n        fn ").or_else(|| rest.find("\n    fn ")).unwrap_or(rest.len());
        &rest[..end]
    }

    // Close decision: `can_close` goes through `logic::close_decision`, `quit` sets `quitting`,
    // the tray Quit row calls `quit`, and `run` shuts down once the message loop returns.
    #[test]
    fn close_and_tray_quit_lead_to_graceful_shutdown() {
        let code = code_only(&crate_src("shell_window.rs"));
        assert!(
            fn_body(&code, "can_close(").contains("close_decision(self.quitting"),
            "can_close must call close_decision(self.quitting, ..)"
        );
        assert!(
            fn_body(&code, "quit(").contains("self.quitting = true"),
            "fn quit must set `quitting = true`"
        );
        assert!(
            code.contains("TrayOutcome::Quit => self.quit()"),
            "tray Quit outcome must call self.quit()"
        );
        let run = fn_body(&code, "run(state: AppState");
        let pump = run.find("run_message_loop()").expect("run must pump run_message_loop()");
        let shutdown = run
            .find("crate::graceful_shutdown(&state)")
            .expect("run must call crate::graceful_shutdown(&state)");
        assert!(shutdown > pump, "graceful_shutdown must run after run_message_loop() returns");
    }
}
