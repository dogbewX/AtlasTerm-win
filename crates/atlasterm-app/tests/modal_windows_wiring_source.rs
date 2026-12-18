//! Spec 10 native-windows wiring checks (job 058, acceptance criterion 1; requirements 11–15),
//! done by reading the crate sources: the modal layer and the Sessions / Settings windows need a
//! live HWND, which `cargo test` must never open. The behavioural logic lives in the pure-Rust
//! `atlasterm_core::{modals, sessions_view, settings_view}` models, tested in `atlasterm-core`.
//! Wrapped in `mod modal_windows_wiring` so `cargo test -p atlasterm-app modal_windows` runs them.

mod modal_windows_wiring {
    use std::path::PathBuf;

    use atlasterm_app_lib::keymap::{route_key, KeyRoute, ShellCommand};
    use atlasterm_core::terminal::KeyModifiers;

    const NEW_FILES: [&str; 3] = ["modal_layer.rs", "sessions_window.rs", "settings_window.rs"];

    fn crate_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    fn repo_root() -> PathBuf {
        crate_dir()
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf()
    }

    fn read(path: &PathBuf) -> String {
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    fn src(file: &str) -> String {
        read(&crate_dir().join("src").join(file))
    }

    /// Strips `//` line comments (incl. doc comments) so comments cannot satisfy a check.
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

    fn code(file: &str) -> String {
        code_only(&src(file))
    }

    /// Code of every `.rs` file directly in `src/`.
    fn all_sources() -> Vec<(String, String)> {
        let dir = crate_dir().join("src");
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.extension().is_some_and(|e| e == "rs") {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                out.push((name, code_only(&read(&path))));
            }
        }
        out
    }

    fn contains_any(haystack: &str, needles: &[&str]) -> bool {
        needles.iter().any(|n| haystack.contains(n))
    }

    /// Body (between matching braces) of the first `fn <name>(` / `fn <name><` in `source`.
    fn fn_body<'a>(source: &'a str, name: &str) -> Option<&'a str> {
        let start = [format!("fn {name}("), format!("fn {name}<")]
            .iter()
            .filter_map(|n| source.find(n.as_str()))
            .min()?;
        let open = start + source[start..].find('{')?;
        let mut depth = 0usize;
        for (i, ch) in source[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&source[open..open + i + 1]);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Identifiers immediately followed by `(` in `text` (function / method calls).
    fn called_idents(text: &str) -> Vec<String> {
        let bytes = text.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
                let s = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'(' {
                    out.push(text[s..i].to_string());
                }
            } else {
                i += 1;
            }
        }
        out
    }

    /// True when `text` mentions `target`, directly or through up to `depth` levels of calls to
    /// functions defined anywhere in the crate's `src/`.
    fn reaches(text: &str, target: &str, sources: &[(String, String)], depth: usize) -> bool {
        if text.contains(target) {
            return true;
        }
        if depth == 0 {
            return false;
        }
        for ident in called_idents(text) {
            for (_, code) in sources {
                if let Some(body) = fn_body(code, &ident) {
                    if body.contains(target) || reaches(body, target, sources, depth - 1) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Text of the `ShellCommand::<variant> =>` match arm in `shell_window.rs` (the dispatcher
    /// aliases `ShellCommand` as `C`, but either spelling is accepted).
    fn command_arm(variant: &str) -> String {
        let shell = code("shell_window.rs");
        let start = [format!("C::{variant} =>"), format!("ShellCommand::{variant} =>")]
            .iter()
            .filter_map(|n| shell.find(n.as_str()))
            .min()
            .unwrap_or_else(|| panic!("shell_window.rs has no `{variant} =>` dispatch arm"));
        let rest = &shell[start..];
        let after_arrow = rest.find("=>").unwrap() + 2;
        let tail = &rest[after_arrow..];
        let trimmed = tail.trim_start();
        let lead = tail.len() - trimmed.len();
        let end = if trimmed.starts_with('{') {
            let mut depth = 0usize;
            let mut end = trimmed.len();
            for (i, ch) in trimmed.char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = i + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            end
        } else {
            trimmed.find(",\n").map(|i| i + 1).unwrap_or(trimmed.len())
        };
        rest[..after_arrow + lead + end].to_string()
    }

    // ---- Requirement 11 / 14: the new modules exist and are declared --------------------------

    #[test]
    fn new_modules_exist() {
        for file in NEW_FILES {
            let path = crate_dir().join("src").join(file);
            assert!(path.is_file(), "missing crates/atlasterm-app/src/{file}");
        }
    }

    #[test]
    fn new_modules_are_declared_in_lib() {
        let lib = code("lib.rs");
        for module in ["modal_layer", "sessions_window", "settings_window"] {
            assert!(
                lib.contains(&format!("mod {module};")),
                "lib.rs must declare `mod {module};`"
            );
        }
    }

    // ---- Criterion 1: no web-stack strings in the new files -----------------------

    #[test]
    fn new_files_have_no_web_stack_strings() {
        for file in NEW_FILES {
            let text = src(file).to_ascii_lowercase();
            for banned in [concat!("tau", "ri"), concat!("web", "view"), concat!("x", "term")] {
                assert!(!text.contains(banned), "{file} must not mention `{banned}`");
            }
        }
    }

    // ---- Criterion 1: the keymap routes Ctrl+Alt+H and Ctrl+, to the new windows ---------------

    const CTRL: KeyModifiers = KeyModifiers::new(false, true, false);
    const CTRL_ALT: KeyModifiers = KeyModifiers::new(false, true, true);
    const CTRL_SHIFT: KeyModifiers = KeyModifiers::new(true, true, false);
    const VK_OEM_COMMA: u16 = 0xBC;

    fn vk_letter(c: char) -> u16 {
        c.to_ascii_uppercase() as u16
    }

    #[test]
    fn keymap_routes_sessions_and_settings_chords() {
        assert_eq!(
            route_key(vk_letter('H'), CTRL_ALT),
            KeyRoute::Command(ShellCommand::SessionsWindow),
            "Ctrl+Alt+H must open the Sessions window"
        );
        assert_eq!(
            route_key(VK_OEM_COMMA, CTRL),
            KeyRoute::Command(ShellCommand::Settings),
            "Ctrl+, must open the Settings window"
        );
    }

    #[test]
    fn keymap_routes_modal_entry_chords() {
        for (vk, mods, cmd, label) in [
            (vk_letter('N'), CTRL_ALT, ShellCommand::NewAgent, "Ctrl+Alt+N"),
            (vk_letter('G'), CTRL_ALT, ShellCommand::NewWorktree, "Ctrl+Alt+G"),
            (vk_letter('N'), CTRL_SHIFT, ShellCommand::NewSection, "Ctrl+Shift+N"),
            (vk_letter('O'), CTRL_SHIFT, ShellCommand::OpenFolder, "Ctrl+Shift+O"),
        ] {
            assert_eq!(route_key(vk, mods), KeyRoute::Command(cmd), "{label}");
        }
    }

    #[test]
    fn sessions_command_dispatches_to_sessions_window() {
        let sources = all_sources();
        let arm = command_arm("SessionsWindow");
        assert!(
            reaches(&arm, "sessions_window::", &sources, 3),
            "the SessionsWindow command must open `sessions_window` (arm: {arm})"
        );
        assert!(!arm.contains("coming soon"), "SessionsWindow is no longer a placeholder");
    }

    #[test]
    fn settings_command_dispatches_to_settings_window() {
        let sources = all_sources();
        let arm = command_arm("Settings");
        assert!(
            reaches(&arm, "settings_window::", &sources, 3),
            "the Settings command must open `settings_window` (arm: {arm})"
        );
        assert!(!arm.contains("coming soon"), "Settings is no longer a placeholder");
    }

    #[test]
    fn modal_entry_commands_open_the_modal_layer() {
        let sources = all_sources();
        for variant in ["NewAgent", "NewWorktree", "NewSection"] {
            let arm = command_arm(variant);
            assert!(!arm.contains("coming soon"), "{variant} must not be a placeholder");
            assert!(
                reaches(&arm, "modal_layer", &sources, 3)
                    || reaches(&arm, "modals::", &sources, 3)
                    || reaches(&arm, "open_modal", &sources, 3)
                    || reaches(&arm, "Modal", &sources, 3),
                "{variant} must open its modal through the modal layer (arm: {arm})"
            );
        }
    }

    #[test]
    fn window_placeholders_are_gone() {
        let shell = src("shell_window.rs");
        for placeholder in [
            "Sessions window: coming soon",
            "Settings window: coming soon",
            "New Agent dialog: coming soon",
            "New Worktree dialog: coming soon",
        ] {
            assert!(!shell.contains(placeholder), "remove placeholder `{placeholder}`");
        }
    }

    // ---- Requirement 11: modal layer -----------------------------------------------------------

    #[test]
    fn modal_layer_paints_on_the_shared_d2d_painter_without_extra_hwnds() {
        let layer = code("modal_layer.rs");
        assert!(
            contains_any(&layer, &["D2DPainter", "d2d_painter"]),
            "modal layer paints through atlasterm-win's d2d_painter"
        );
        assert!(layer.contains("ui_kit"), "modal layer draws with ui_kit widgets");
        for banned in ["CreateWindowEx", concat!("D2DWindow", "::create"), "WindowConfig", "DialogBox"] {
            assert!(!layer.contains(banned), "modal layer must not create an HWND (`{banned}`)");
        }
    }

    #[test]
    fn modal_layer_drives_the_core_view_models() {
        let layer = code("modal_layer.rs");
        assert!(
            layer.contains("modals"),
            "modal layer must wrap the pure atlasterm_core::modals view models"
        );
        for model in [
            "license_gate",
            "default_folder",
            "integration_offer",
            "section",
            "new_agent",
            "worktree",
            "terminal_prompts",
            "update_prompt",
            "about",
        ] {
            assert!(
                layer.contains(model) || all_sources().iter().any(|(n, c)| n != "modal_layer.rs"
                    && c.contains(&format!("modals::{model}"))),
                "the app must host the `{model}` modal"
            );
        }
    }

    #[test]
    fn modal_layer_has_scrim_focus_trap_and_enter_esc() {
        let raw = src("modal_layer.rs").to_ascii_lowercase();
        assert!(raw.contains("scrim"), "modal layer paints a dim scrim");
        let layer = code("modal_layer.rs");
        assert!(
            contains_any(&layer, &["0x1B", "0x1b", "ESCAPE", "Escape", "Esc"]),
            "modal layer handles Esc"
        );
        assert!(
            contains_any(&layer, &["0x0D", "0x0d", "RETURN", "Enter"]),
            "modal layer handles Enter"
        );
        assert!(
            contains_any(&layer, &["0x09", "TAB", "Tab"]),
            "modal layer traps Tab focus order"
        );
        assert!(
            contains_any(&layer, &["focus", "Focus"]),
            "modal layer tracks the focused control"
        );
    }

    #[test]
    fn shell_window_hosts_the_modal_layer() {
        let shell = code("shell_window.rs");
        assert!(shell.contains("modal_layer"), "shell_window must own a modal layer");
    }

    #[test]
    fn license_gate_quit_posts_quit_message() {
        let sources = all_sources();
        let app: String = sources.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        assert!(
            app.contains("license_gate") || app.contains("LicenseGate"),
            "the shell must show the LicenseGate"
        );
        assert!(
            contains_any(&app, &["PostQuitMessage", "post_quit", "quit_on_destroy", "app_quit"]),
            "LicenseGate Quit must end the message loop"
        );
    }

    #[test]
    fn default_folder_choose_uses_native_picker() {
        let sources = all_sources();
        let app: String = sources.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join("\n");
        assert!(app.contains("pick_folder"), "Choose… calls shell_ui::pick_folder");
        let ui = read(&repo_root().join("crates/atlasterm-win/src/shell_ui.rs"));
        assert!(ui.contains("pub fn pick_folder("), "shell_ui::pick_folder must stay public");
    }

    // ---- Requirements 12–14: Sessions and Settings windows ------------------------------------

    fn assert_window_basics(file: &str, title_word: &str, w: &str, h: &str) {
        let raw = src(file);
        let code = code_only(&raw);
        let em = format!("AtlasTerm \u{2014} {title_word}");
        let escaped = format!("AtlasTerm \\u{{2014}} {title_word}");
        assert!(
            raw.contains(&em) || raw.contains(&escaped),
            "{file} must title the window `{em}`"
        );
        assert!(code.contains(w) && code.contains(h), "{file} must open at {w}x{h}");
        assert!(code.contains("d2d_window"), "{file} hosts on atlasterm-win's d2d_window");
        assert!(code.contains("WindowHandler"), "{file} implements d2d_window::WindowHandler");
        assert!(
            contains_any(&code, &["D2DPainter", "d2d_painter"]),
            "{file} paints with Direct2D"
        );
        assert!(
            contains_any(
                &code,
                &["SetForegroundWindow", "BringWindowToTop", "raise", "bring_to_front", "focus_existing"]
            ),
            "{file} must raise the existing window instead of opening a second instance"
        );
        assert!(
            contains_any(&code.to_ascii_lowercase(), &["destroy", "impl drop"]),
            "{file} must clean up when the window is destroyed"
        );
        assert!(
            code.contains("quit_on_destroy: false") || code.contains("quit_on_destroy:false"),
            "closing {file}'s window must not quit the app"
        );
    }

    #[test]
    fn sessions_window_basics() {
        assert_window_basics("sessions_window.rs", "Sessions", "960", "540");
    }

    #[test]
    fn settings_window_basics() {
        assert_window_basics("settings_window.rs", "Settings", "760", "520");
    }

    #[test]
    fn sessions_window_uses_the_pure_sessions_view() {
        let code = code("sessions_window.rs");
        assert!(code.contains("sessions_view"), "uses atlasterm_core::sessions_view");
        assert!(
            contains_any(&code, &["SessionsView", "CommandsView"]),
            "drives SessionsView / CommandsView"
        );
        assert!(
            contains_any(&code, &["TrackPopupMenu", "menus::", "HMENU", "popup_menu", "context_menu"]),
            "row right-click shows a native HMENU"
        );
    }

    #[test]
    fn settings_window_uses_the_pure_settings_view_and_applies_live() {
        let code = code("settings_window.rs");
        assert!(code.contains("settings_view"), "uses atlasterm_core::settings_view");
        assert!(
            contains_any(&code, &["ConfigStore", "config_update", "settings_commands"]),
            "control changes patch ConfigStore"
        );
        assert!(
            contains_any(&code, &["WindowWaker", "waker", "wake("]),
            "control changes notify the main window through WindowWaker"
        );
        assert!(code.contains("SHORTCUTS"), "Shortcuts tab is generated from the keymap table");
    }

    #[test]
    fn main_window_close_closes_both_windows() {
        let sources = all_sources();
        let shell = sources
            .iter()
            .filter(|(n, _)| n == "shell_window.rs" || n == "main.rs" || n == "lib.rs")
            .map(|(_, c)| c.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for module in ["sessions_window", "settings_window"] {
            assert!(shell.contains(module), "the main shell must manage `{module}`");
            let code = code(&format!("{module}.rs"));
            assert!(
                contains_any(&code, &["pub fn close", "pub fn close_all", "pub fn shutdown", "pub fn destroy"]),
                "`{module}` must expose a close entry point for main-window shutdown"
            );
        }
    }

    // ---- Requirement 15: docs ------------------------------------------------------------------

    #[test]
    fn architecture_doc_lists_window_and_modal_inventory() {
        let doc = read(&repo_root().join("docs/ARCHITECTURE.md"));
        for name in ["modal_layer", "sessions_window", "settings_window"] {
            assert!(doc.contains(name), "docs/ARCHITECTURE.md must mention `{name}`");
        }
    }

    #[test]
    fn spec_mapping_covers_spec_10() {
        let doc = read(&repo_root().join("docs/SPEC-MAPPING.md"));
        for name in ["modal_layer", "sessions_window", "settings_window"] {
            assert!(doc.contains(name), "docs/SPEC-MAPPING.md must map `{name}`");
        }
    }

    #[test]
    fn specs_readme_marks_spec_10_done() {
        let doc = read(&repo_root().join("docs/specs/README.md"));
        let line = doc
            .lines()
            .find(|l| l.contains("10-native-sessions-settings-and-modals"))
            .expect("spec 10 row in docs/specs/README.md")
            .to_ascii_lowercase();
        let rows_mentioning_10: Vec<String> = doc
            .lines()
            .filter(|l| l.contains("10-native-sessions-settings-and-modals") || l.contains("`10`"))
            .map(|l| l.to_ascii_lowercase())
            .collect();
        let marked = |l: &str| contains_any(l, &["done", "merged", "complete", "\u{2705}", "\u{2713}"]);
        assert!(
            marked(&line) || rows_mentioning_10.iter().any(|l| marked(l)),
            "docs/specs/README.md must mark spec 10 done"
        );
    }
}
