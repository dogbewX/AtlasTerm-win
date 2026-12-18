//! Pure-Rust Windows shortcut router for the native shell (`docs/ARCHITECTURE.md` §4.5).
//!
//! App chords use `Ctrl+Shift`, `Ctrl+Alt` and `Alt` so terminal `Ctrl` chords (`Ctrl+C`,
//! `Ctrl+W`, `Ctrl+R`, `Ctrl+D`, `Ctrl+Z`, …) always reach the focused pane. Anything the router
//! does not claim is forwarded to the pane through the core `Win32InputEncoder`
//! ([`atlasterm_core::terminal::input_encoder::encode_key_down`]).

use atlasterm_core::session::split_node::Direction;
use atlasterm_core::terminal::input_encoder::{encode_key_down, KeyModifiers};

/// Win32 virtual-key codes the router matches on.
pub mod vk {
    pub const TAB: u16 = 0x09;
    pub const RETURN: u16 = 0x0D;
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
    pub const KEY_0: u16 = 0x30;
    pub const KEY_1: u16 = 0x31;
    pub const KEY_2: u16 = 0x32;
    pub const KEY_3: u16 = 0x33;
    pub const KEY_4: u16 = 0x34;
    pub const KEY_9: u16 = 0x39;
    pub const OEM_COMMA: u16 = 0xBC;
    pub const OEM_PERIOD: u16 = 0xBE;

    /// Virtual key of an ASCII letter (`'a'`/`'A'` → `0x41`).
    pub const fn letter(c: char) -> u16 {
        (c.to_ascii_uppercase() as u8) as u16
    }
}

/// Shell action a shortcut resolves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellCommand {
    NewSession,
    ClosePane,
    CloseTab,
    FocusPane(Direction),
    NextTab,
    PreviousTab,
    /// `Alt+1…9`; 0-based tab index (`Alt+1` → `0`).
    SelectTab(usize),
    NextSection,
    PreviousSection,
    LayoutSideBySide,
    LayoutStacked,
    LayoutThreeColumns,
    LayoutFourGrid,
    ExpandSession,
    RenameTab,
    JumpToNextBlocked,
    ToggleSidebar,
    ToggleInspector,
    ShowCommands,
    SaveSelectionAsCommand,
    NewSection,
    OpenFolder,
    NewAgent,
    NewWorktree,
    SessionsWindow,
    Settings,
    Copy,
    Paste,
    PasteSelection,
    Interrupt,
}

/// Separate native windows the main window opens (spec 10): `OpenSessions` (`Ctrl+Alt+H`,
/// [`ShellCommand::SessionsWindow`]) opens `sessions_window`, `OpenSettings` (`Ctrl+,`,
/// [`ShellCommand::Settings`]) opens `settings_window`. Each is a single raised-if-open instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuxWindow {
    /// `sessions_window::SessionsWindowHost` (960x540, `AtlasTerm — Sessions`).
    Sessions,
    /// `settings_window::SettingsWindowHost` (760x520, `AtlasTerm — Settings`).
    Settings,
}

/// Which native window a command opens (`OpenSessions` / `OpenSettings`), if any.
pub fn aux_window_for(cmd: ShellCommand) -> Option<AuxWindow> {
    match cmd {
        ShellCommand::SessionsWindow => Some(AuxWindow::Sessions),
        ShellCommand::Settings => Some(AuxWindow::Settings),
        _ => None,
    }
}

/// Router decision for one `WM_KEYDOWN` / `WM_SYSKEYDOWN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRoute {
    /// The shell handles the chord; nothing reaches the pane.
    Command(ShellCommand),
    /// The key belongs to the focused pane (encode with [`encode_for_pane`]).
    Forward,
}

/// Resolves a virtual key + modifiers to a shell command or a pane forward.
pub fn route_key(vk_code: u16, mods: KeyModifiers) -> KeyRoute {
    match lookup(vk_code, mods) {
        Some(cmd) => KeyRoute::Command(cmd),
        None => KeyRoute::Forward,
    }
}

/// Bytes to write to the focused pane's ConPTY: `None` when the chord is a shell command,
/// otherwise exactly what the core encoder produces (`None` when the key arrives as text through
/// `WM_CHAR` or has no VT mapping).
pub fn encode_for_pane(vk_code: u16, mods: KeyModifiers, app_cursor_mode: bool) -> Option<Vec<u8>> {
    match route_key(vk_code, mods) {
        KeyRoute::Command(_) => None,
        KeyRoute::Forward => encode_key_down(vk_code, mods, app_cursor_mode),
    }
}

fn lookup(vk_code: u16, m: KeyModifiers) -> Option<ShellCommand> {
    use ShellCommand::*;
    let letter = |c: char| vk::letter(c) == vk_code;
    match (m.ctrl, m.alt, m.shift) {
        // Ctrl+Shift
        (true, false, true) => match vk_code {
            vk::TAB => Some(PreviousTab),
            vk::RETURN => Some(ExpandSession),
            vk::OEM_PERIOD => Some(Interrupt),
            _ if letter('T') => Some(NewSession),
            _ if letter('W') => Some(ClosePane),
            _ if letter('R') => Some(RenameTab),
            _ if letter('S') => Some(SaveSelectionAsCommand),
            _ if letter('N') => Some(NewSection),
            _ if letter('O') => Some(OpenFolder),
            _ if letter('C') => Some(Copy),
            _ if letter('V') => Some(Paste),
            _ => None,
        },
        // Ctrl+Alt
        (true, true, false) => match vk_code {
            vk::DOWN => Some(NextSection),
            vk::UP => Some(PreviousSection),
            vk::KEY_2 => Some(LayoutSideBySide),
            vk::KEY_3 => Some(LayoutThreeColumns),
            vk::KEY_4 => Some(LayoutFourGrid),
            _ if letter('W') => Some(CloseTab),
            _ if letter('B') => Some(JumpToNextBlocked),
            _ if letter('S') => Some(ToggleSidebar),
            _ if letter('I') => Some(ToggleInspector),
            _ if letter('C') => Some(ShowCommands),
            _ if letter('N') => Some(NewAgent),
            _ if letter('G') => Some(NewWorktree),
            _ if letter('H') => Some(SessionsWindow),
            _ => None,
        },
        // Ctrl+Alt+Shift
        (true, true, true) => match vk_code {
            vk::KEY_2 => Some(LayoutStacked),
            _ => None,
        },
        // Ctrl only
        (true, false, false) => match vk_code {
            vk::TAB => Some(NextTab),
            vk::OEM_COMMA => Some(Settings),
            _ => None,
        },
        // Alt only
        (false, true, false) => match vk_code {
            vk::LEFT => Some(FocusPane(Direction::Left)),
            vk::RIGHT => Some(FocusPane(Direction::Right)),
            vk::UP => Some(FocusPane(Direction::Up)),
            vk::DOWN => Some(FocusPane(Direction::Down)),
            vk::KEY_1..=vk::KEY_9 => Some(SelectTab((vk_code - vk::KEY_1) as usize)),
            _ => None,
        },
        // Alt+Shift
        (false, true, true) => match vk_code {
            _ if letter('V') => Some(PasteSelection),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CS: KeyModifiers = KeyModifiers::new(true, true, false);
    const CA: KeyModifiers = KeyModifiers::new(false, true, true);

    #[test]
    fn app_chords_route_to_commands() {
        assert_eq!(
            route_key(vk::letter('T'), CS),
            KeyRoute::Command(ShellCommand::NewSession)
        );
        assert_eq!(
            route_key(vk::KEY_2, KeyModifiers::new(true, true, true)),
            KeyRoute::Command(ShellCommand::LayoutStacked)
        );
        assert_eq!(
            route_key(vk::letter('B'), CA),
            KeyRoute::Command(ShellCommand::JumpToNextBlocked)
        );
        assert_eq!(
            route_key(vk::KEY_9, KeyModifiers::ALT),
            KeyRoute::Command(ShellCommand::SelectTab(8))
        );
    }

    /// Settings ▸ Shortcuts is generated from this router: every chord it lists must route to
    /// the command it names.
    #[test]
    fn settings_shortcut_table_matches_router() {
        use atlasterm_core::settings_view::SHORTCUTS;
        for row in SHORTCUTS {
            assert_eq!(row.chords.len(), row.commands.len(), "{}", row.action);
            for (chord, expected) in row.chords.iter().zip(row.commands) {
                let mods = KeyModifiers::new(chord.shift, chord.ctrl, chord.alt);
                let KeyRoute::Command(cmd) = route_key(chord.vk, mods) else {
                    panic!("{} chord {chord:?} is not routed", row.action);
                };
                let name = format!("{cmd:?}");
                let name = name.split('(').next().unwrap_or_default();
                assert_eq!(name, *expected, "{}", row.action);
            }
        }
    }

    #[test]
    fn sessions_and_settings_chords_open_their_windows() {
        let open = |vk, mods| match route_key(vk, mods) {
            KeyRoute::Command(cmd) => aux_window_for(cmd),
            KeyRoute::Forward => None,
        };
        assert_eq!(
            open(vk::letter('H'), KeyModifiers::new(false, true, true)),
            Some(AuxWindow::Sessions)
        );
        assert_eq!(open(vk::OEM_COMMA, KeyModifiers::CTRL), Some(AuxWindow::Settings));
        assert_eq!(aux_window_for(ShellCommand::NewSession), None);
    }

    #[test]
    fn terminal_ctrl_chords_are_forwarded() {
        for c in ['C', 'W', 'R', 'D', 'Z'] {
            assert_eq!(
                route_key(vk::letter(c), KeyModifiers::CTRL),
                KeyRoute::Forward
            );
        }
        assert_eq!(
            encode_for_pane(vk::letter('C'), KeyModifiers::CTRL, false),
            Some(vec![0x03])
        );
    }
}
