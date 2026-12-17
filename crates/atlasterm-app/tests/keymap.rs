//! Acceptance tests for the native shell's Windows shortcut router (spec 09 §3.1, job 052
//! criterion 1; shortcut table in `docs/ARCHITECTURE.md` §4.5).
//!
//! The router is pure Rust: it sees a Win32 virtual-key code plus modifier state (as delivered by
//! `WM_KEYDOWN` / `WM_SYSKEYDOWN`) and decides whether the chord is an app shortcut or must be
//! forwarded to the focused pane's ConPTY through the core `encode_key_down` encoder. Terminal
//! `Ctrl` chords (`Ctrl+C`, `Ctrl+W`, `Ctrl+R`, `Ctrl+D`, `Ctrl+Z`) are never hijacked. Tests live
//! in a `keymap` module so `cargo test -p atlasterm-app keymap` selects them.
//!
//! Contract assumed by these tests (`crates/atlasterm-app/src/keymap.rs`, exported from the lib
//! crate as `atlasterm_app_lib::keymap`):
//!
//! ```ignore
//! use atlasterm_core::session::Direction;
//! use atlasterm_core::terminal::KeyModifiers;
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum ShellCommand {
//!     NewSession,                 // Ctrl+Shift+T  ("New tab" in §4.5, "New Session" in the File menu)
//!     ClosePane,                  // Ctrl+Shift+W
//!     CloseTab,                   // Ctrl+Alt+W
//!     FocusPane(Direction),       // Alt+Left/Up/Right/Down
//!     NextTab,                    // Ctrl+Tab
//!     PreviousTab,                // Ctrl+Shift+Tab
//!     SelectTab(usize),           // Alt+1..9 -> 0-based tab index 0..=8
//!     NextSection,                // Ctrl+Alt+Down
//!     PreviousSection,            // Ctrl+Alt+Up
//!     LayoutSideBySide,           // Ctrl+Alt+2
//!     LayoutStacked,              // Ctrl+Alt+Shift+2
//!     LayoutThreeColumns,         // Ctrl+Alt+3
//!     LayoutFourGrid,             // Ctrl+Alt+4
//!     ExpandSession,              // Ctrl+Shift+Enter
//!     RenameTab,                  // Ctrl+Shift+R
//!     JumpToNextBlocked,          // Ctrl+Alt+B
//!     ToggleSidebar,              // Ctrl+Alt+S
//!     ToggleInspector,            // Ctrl+Alt+I
//!     ShowCommands,               // Ctrl+Alt+C
//!     SaveSelectionAsCommand,     // Ctrl+Shift+S
//!     NewSection,                 // Ctrl+Shift+N
//!     OpenFolder,                 // Ctrl+Shift+O
//!     NewAgent,                   // Ctrl+Alt+N
//!     NewWorktree,                // Ctrl+Alt+G
//!     SessionsWindow,             // Ctrl+Alt+H
//!     Settings,                   // Ctrl+,           (VK_OEM_COMMA = 0xBC)
//!     Copy,                       // Ctrl+Shift+C
//!     Paste,                      // Ctrl+Shift+V
//!     PasteSelection,             // Alt+Shift+V
//!     Interrupt,                  // Ctrl+Shift+.     (VK_OEM_PERIOD = 0xBE)
//! }
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum KeyRoute {
//!     Command(ShellCommand),      // handled by the shell, nothing reaches the pane
//!     Forward,                    // send to the focused pane
//! }
//!
//! /// Decide what a `WM_KEYDOWN`/`WM_SYSKEYDOWN` chord does.
//! pub fn route_key(vk: u16, mods: KeyModifiers) -> KeyRoute;
//!
//! /// Bytes for the focused pane: `None` when the chord is a shell command, otherwise exactly
//! /// `atlasterm_core::terminal::encode_key_down(vk, mods, app_cursor_mode)`.
//! pub fn encode_for_pane(vk: u16, mods: KeyModifiers, app_cursor_mode: bool) -> Option<Vec<u8>>;
//! ```

mod keymap {
    use std::collections::HashSet;

    use atlasterm_app_lib::keymap::{encode_for_pane, route_key, KeyRoute, ShellCommand};
    use atlasterm_core::session::Direction;
    use atlasterm_core::terminal::{encode_key_down, KeyModifiers};

    // Win32 virtual-key codes.
    const VK_TAB: u16 = 0x09;
    const VK_RETURN: u16 = 0x0D;
    const VK_ESCAPE: u16 = 0x1B;
    const VK_LEFT: u16 = 0x25;
    const VK_UP: u16 = 0x26;
    const VK_RIGHT: u16 = 0x27;
    const VK_DOWN: u16 = 0x28;
    const VK_F5: u16 = 0x74;
    const VK_OEM_COMMA: u16 = 0xBC;
    const VK_OEM_PERIOD: u16 = 0xBE;

    fn digit(n: u8) -> u16 {
        0x30 + n as u16
    }

    fn key(c: char) -> u16 {
        assert!(c.is_ascii_uppercase());
        c as u16
    }

    const NONE: KeyModifiers = KeyModifiers::NONE;
    const CTRL: KeyModifiers = KeyModifiers::new(false, true, false);
    const ALT: KeyModifiers = KeyModifiers::new(false, false, true);
    const SHIFT: KeyModifiers = KeyModifiers::new(true, false, false);
    const CTRL_SHIFT: KeyModifiers = KeyModifiers::new(true, true, false);
    const CTRL_ALT: KeyModifiers = KeyModifiers::new(false, true, true);
    const ALT_SHIFT: KeyModifiers = KeyModifiers::new(true, false, true);
    const CTRL_ALT_SHIFT: KeyModifiers = KeyModifiers::new(true, true, true);

    fn cmd(c: ShellCommand) -> KeyRoute {
        KeyRoute::Command(c)
    }

    /// The full §4.5 table, one row per chord.
    fn table() -> Vec<(&'static str, u16, KeyModifiers, ShellCommand)> {
        use ShellCommand::*;
        vec![
            ("Ctrl+Shift+T", key('T'), CTRL_SHIFT, NewSession),
            ("Ctrl+Shift+W", key('W'), CTRL_SHIFT, ClosePane),
            ("Ctrl+Alt+W", key('W'), CTRL_ALT, CloseTab),
            ("Alt+Left", VK_LEFT, ALT, FocusPane(Direction::Left)),
            ("Alt+Up", VK_UP, ALT, FocusPane(Direction::Up)),
            ("Alt+Right", VK_RIGHT, ALT, FocusPane(Direction::Right)),
            ("Alt+Down", VK_DOWN, ALT, FocusPane(Direction::Down)),
            ("Ctrl+Tab", VK_TAB, CTRL, NextTab),
            ("Ctrl+Shift+Tab", VK_TAB, CTRL_SHIFT, PreviousTab),
            ("Ctrl+Alt+Down", VK_DOWN, CTRL_ALT, NextSection),
            ("Ctrl+Alt+Up", VK_UP, CTRL_ALT, PreviousSection),
            ("Ctrl+Alt+2", digit(2), CTRL_ALT, LayoutSideBySide),
            ("Ctrl+Alt+Shift+2", digit(2), CTRL_ALT_SHIFT, LayoutStacked),
            ("Ctrl+Alt+3", digit(3), CTRL_ALT, LayoutThreeColumns),
            ("Ctrl+Alt+4", digit(4), CTRL_ALT, LayoutFourGrid),
            ("Ctrl+Shift+Enter", VK_RETURN, CTRL_SHIFT, ExpandSession),
            ("Ctrl+Shift+R", key('R'), CTRL_SHIFT, RenameTab),
            ("Ctrl+Alt+B", key('B'), CTRL_ALT, JumpToNextBlocked),
            ("Ctrl+Alt+S", key('S'), CTRL_ALT, ToggleSidebar),
            ("Ctrl+Alt+I", key('I'), CTRL_ALT, ToggleInspector),
            ("Ctrl+Alt+C", key('C'), CTRL_ALT, ShowCommands),
            ("Ctrl+Shift+S", key('S'), CTRL_SHIFT, SaveSelectionAsCommand),
            ("Ctrl+Shift+N", key('N'), CTRL_SHIFT, NewSection),
            ("Ctrl+Shift+O", key('O'), CTRL_SHIFT, OpenFolder),
            ("Ctrl+Alt+N", key('N'), CTRL_ALT, NewAgent),
            ("Ctrl+Alt+G", key('G'), CTRL_ALT, NewWorktree),
            ("Ctrl+Alt+H", key('H'), CTRL_ALT, SessionsWindow),
            ("Ctrl+,", VK_OEM_COMMA, CTRL, Settings),
            ("Ctrl+Shift+C", key('C'), CTRL_SHIFT, Copy),
            ("Ctrl+Shift+V", key('V'), CTRL_SHIFT, Paste),
            ("Alt+Shift+V", key('V'), ALT_SHIFT, PasteSelection),
            ("Ctrl+Shift+.", VK_OEM_PERIOD, CTRL_SHIFT, Interrupt),
        ]
    }

    #[test]
    fn keymap_every_architecture_chord_maps_to_its_command() {
        for (label, vk, mods, expected) in table() {
            assert_eq!(route_key(vk, mods), cmd(expected), "{label}");
        }
    }

    #[test]
    fn keymap_table_chords_and_commands_are_unique() {
        let mut chords = HashSet::new();
        let mut commands: Vec<ShellCommand> = Vec::new();
        for (label, vk, mods, command) in table() {
            assert!(chords.insert((vk, mods)), "duplicate chord {label}");
            assert!(!commands.contains(&command), "duplicate command for {label}");
            commands.push(command);
        }
    }

    #[test]
    fn keymap_alt_digits_select_tabs_by_zero_based_index() {
        for n in 1..=9u8 {
            assert_eq!(
                route_key(digit(n), ALT),
                cmd(ShellCommand::SelectTab(n as usize - 1)),
                "Alt+{n}"
            );
        }
    }

    #[test]
    fn keymap_alt_zero_is_not_a_tab_shortcut() {
        assert_eq!(route_key(digit(0), ALT), KeyRoute::Forward);
    }

    #[test]
    fn keymap_terminal_ctrl_chords_are_never_hijacked() {
        for c in ['C', 'W', 'R', 'D', 'Z'] {
            assert_eq!(route_key(key(c), CTRL), KeyRoute::Forward, "Ctrl+{c}");
        }
    }

    #[test]
    fn keymap_terminal_ctrl_chords_reach_the_pane_as_control_bytes() {
        for (c, byte) in [('C', 0x03u8), ('W', 0x17), ('R', 0x12), ('D', 0x04), ('Z', 0x1A)] {
            assert_eq!(
                encode_for_pane(key(c), CTRL, false),
                Some(vec![byte]),
                "Ctrl+{c} must be forwarded as its control byte"
            );
        }
    }

    #[test]
    fn keymap_common_terminal_ctrl_chords_are_forwarded() {
        // Readline / shell chords that must keep working inside panes.
        for c in ['A', 'B', 'E', 'F', 'K', 'L', 'N', 'P', 'T', 'U', 'V', 'S', 'O', 'G', 'H', 'I'] {
            assert_eq!(route_key(key(c), CTRL), KeyRoute::Forward, "Ctrl+{c}");
        }
    }

    #[test]
    fn keymap_unmapped_keys_are_forwarded() {
        let cases: &[(&str, u16, KeyModifiers)] = &[
            ("A", key('A'), NONE),
            ("Shift+A", key('A'), SHIFT),
            ("Enter", VK_RETURN, NONE),
            ("Shift+Enter", VK_RETURN, SHIFT),
            ("Ctrl+Enter", VK_RETURN, CTRL),
            ("Tab", VK_TAB, NONE),
            ("Shift+Tab", VK_TAB, SHIFT),
            ("Escape", VK_ESCAPE, NONE),
            ("Left", VK_LEFT, NONE),
            ("Up", VK_UP, NONE),
            ("Ctrl+Left", VK_LEFT, CTRL),
            ("Shift+Right", VK_RIGHT, SHIFT),
            ("F5", VK_F5, NONE),
            ("Alt+F", key('F'), ALT),
            ("Alt+B", key('B'), ALT),
            ("Ctrl+1", digit(1), CTRL),
            ("Ctrl+Shift+X", key('X'), CTRL_SHIFT),
            ("Ctrl+Alt+X", key('X'), CTRL_ALT),
            ("Ctrl+Alt+5", digit(5), CTRL_ALT),
            ("Ctrl+.", VK_OEM_PERIOD, CTRL),
            ("Comma", VK_OEM_COMMA, NONE),
        ];
        for (label, vk, mods) in cases {
            assert_eq!(route_key(*vk, *mods), KeyRoute::Forward, "{label}");
        }
    }

    #[test]
    fn keymap_modifier_sets_must_match_exactly() {
        // Dropping or adding a modifier changes the chord.
        assert_eq!(route_key(key('T'), CTRL), KeyRoute::Forward, "Ctrl+T");
        assert_eq!(route_key(key('T'), CTRL_ALT_SHIFT), KeyRoute::Forward, "Ctrl+Alt+Shift+T");
        assert_eq!(route_key(key('S'), CTRL), KeyRoute::Forward, "Ctrl+S");
        assert_eq!(route_key(key('V'), CTRL), KeyRoute::Forward, "Ctrl+V");
        assert_eq!(route_key(key('V'), ALT), KeyRoute::Forward, "Alt+V");
        assert_eq!(route_key(VK_DOWN, CTRL), KeyRoute::Forward, "Ctrl+Down");
        assert_eq!(route_key(VK_LEFT, ALT_SHIFT), KeyRoute::Forward, "Alt+Shift+Left");
        assert_eq!(route_key(digit(2), ALT_SHIFT), KeyRoute::Forward, "Alt+Shift+2");
        assert_eq!(route_key(VK_OEM_COMMA, CTRL_SHIFT), KeyRoute::Forward, "Ctrl+Shift+,");
        // Ctrl+Alt+2 vs Ctrl+Alt+Shift+2 are distinct layouts.
        assert_ne!(route_key(digit(2), CTRL_ALT), route_key(digit(2), CTRL_ALT_SHIFT));
    }

    #[test]
    fn keymap_shell_commands_send_nothing_to_the_pane() {
        for (label, vk, mods, _) in table() {
            assert_eq!(encode_for_pane(vk, mods, false), None, "{label}");
        }
        for n in 1..=9u8 {
            assert_eq!(encode_for_pane(digit(n), ALT, false), None, "Alt+{n}");
        }
    }

    #[test]
    fn keymap_forwarded_keys_use_the_core_input_encoder() {
        let cases: &[(u16, KeyModifiers)] = &[
            (VK_UP, NONE),
            (VK_LEFT, CTRL),
            (VK_RETURN, NONE),
            (VK_TAB, SHIFT),
            (VK_ESCAPE, NONE),
            (VK_F5, NONE),
            (key('F'), ALT),
            (key('C'), CTRL),
            (key('A'), NONE),
        ];
        for &(vk, mods) in cases {
            for app_cursor in [false, true] {
                assert_eq!(
                    encode_for_pane(vk, mods, app_cursor),
                    encode_key_down(vk, mods, app_cursor),
                    "vk={vk:#x} mods={mods:?} app_cursor={app_cursor}"
                );
            }
        }
    }

    #[test]
    fn keymap_forwarded_arrows_honour_application_cursor_mode() {
        assert_eq!(encode_for_pane(VK_UP, NONE, false), Some(b"\x1b[A".to_vec()));
        assert_eq!(encode_for_pane(VK_UP, NONE, true), Some(b"\x1bOA".to_vec()));
    }
}
