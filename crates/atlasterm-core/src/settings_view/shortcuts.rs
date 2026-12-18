//! Settings ▸ Shortcuts: the read-only Windows shortcut table (`docs/ARCHITECTURE.md` §4.5).
//!
//! Each row carries the exact chords it lists and the `ShellCommand` variants those chords route
//! to in `atlasterm-app::keymap`. The keymap's unit tests route every chord here through
//! `route_key`, so the table, the router and the doc cannot drift apart.

/// Win32 virtual-key codes used by the table.
pub mod vk {
    pub const TAB: u16 = 0x09;
    pub const RETURN: u16 = 0x0D;
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
    pub const KEY_1: u16 = 0x31;
    pub const KEY_2: u16 = 0x32;
    pub const KEY_3: u16 = 0x33;
    pub const KEY_4: u16 = 0x34;
    pub const KEY_5: u16 = 0x35;
    pub const KEY_6: u16 = 0x36;
    pub const KEY_7: u16 = 0x37;
    pub const KEY_8: u16 = 0x38;
    pub const KEY_9: u16 = 0x39;
    pub const OEM_COMMA: u16 = 0xBC;
    pub const OEM_PERIOD: u16 = 0xBE;

    /// Virtual key of an ASCII letter (`'a'`/`'A'` → `0x41`).
    pub const fn letter(c: char) -> u16 {
        (c.to_ascii_uppercase() as u8) as u16
    }
}

/// One key chord.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub vk: u16,
}

impl Chord {
    const fn new(ctrl: bool, alt: bool, shift: bool, vk: u16) -> Self {
        Self {
            ctrl,
            alt,
            shift,
            vk,
        }
    }

    /// Display text, modifiers in `Ctrl+Alt+Shift+` order (`Ctrl+Alt+Shift+2`, `Alt+Left`).
    pub fn label(&self) -> String {
        let key = match self.vk {
            vk::TAB => "Tab".to_string(),
            vk::RETURN => "Enter".to_string(),
            vk::LEFT => "Left".to_string(),
            vk::UP => "Up".to_string(),
            vk::RIGHT => "Right".to_string(),
            vk::DOWN => "Down".to_string(),
            vk::OEM_COMMA => ",".to_string(),
            vk::OEM_PERIOD => ".".to_string(),
            k if (0x30..=0x39).contains(&k) || (0x41..=0x5A).contains(&k) => {
                char::from(k as u8).to_string()
            }
            k => format!("0x{k:02X}"),
        };
        let mut out = String::new();
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
        ] {
            if on {
                out.push_str(name);
            }
        }
        out + &key
    }
}

const fn cs(vk: u16) -> Chord {
    Chord::new(true, false, true, vk)
}
const fn ca(vk: u16) -> Chord {
    Chord::new(true, true, false, vk)
}
const fn c(vk: u16) -> Chord {
    Chord::new(true, false, false, vk)
}
const fn a(vk: u16) -> Chord {
    Chord::new(false, true, false, vk)
}

/// One table entry: the action text, the keys text, the chords and the routed commands
/// (`ShellCommand` variant names, `Debug` form without payload, in chord order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutEntry {
    pub action: &'static str,
    pub keys: &'static str,
    pub chords: &'static [Chord],
    pub commands: &'static [&'static str],
}

pub const SHORTCUTS: &[ShortcutEntry] = &[
    ShortcutEntry {
        action: "New tab",
        keys: "Ctrl+Shift+T",
        chords: &[cs(vk::letter('T'))],
        commands: &["NewSession"],
    },
    ShortcutEntry {
        action: "Close pane / Close tab",
        keys: "Ctrl+Shift+W / Ctrl+Alt+W",
        chords: &[cs(vk::letter('W')), ca(vk::letter('W'))],
        commands: &["ClosePane", "CloseTab"],
    },
    ShortcutEntry {
        action: "Focus pane in direction",
        keys: "Alt+← ↑ → ↓",
        chords: &[a(vk::LEFT), a(vk::UP), a(vk::RIGHT), a(vk::DOWN)],
        commands: &["FocusPane", "FocusPane", "FocusPane", "FocusPane"],
    },
    ShortcutEntry {
        action: "Next / previous tab",
        keys: "Ctrl+Tab / Ctrl+Shift+Tab · Alt+1…9",
        chords: &[
            c(vk::TAB),
            cs(vk::TAB),
            a(vk::KEY_1),
            a(vk::KEY_2),
            a(vk::KEY_3),
            a(vk::KEY_4),
            a(vk::KEY_5),
            a(vk::KEY_6),
            a(vk::KEY_7),
            a(vk::KEY_8),
            a(vk::KEY_9),
        ],
        commands: &[
            "NextTab",
            "PreviousTab",
            "SelectTab",
            "SelectTab",
            "SelectTab",
            "SelectTab",
            "SelectTab",
            "SelectTab",
            "SelectTab",
            "SelectTab",
            "SelectTab",
        ],
    },
    ShortcutEntry {
        action: "Next / previous section",
        keys: "Ctrl+Alt+↓ / Ctrl+Alt+↑",
        chords: &[ca(vk::DOWN), ca(vk::UP)],
        commands: &["NextSection", "PreviousSection"],
    },
    ShortcutEntry {
        action: "Layout: 2 / 2 stacked / 3 / 4",
        keys: "Ctrl+Alt+2 / Ctrl+Alt+Shift+2 / Ctrl+Alt+3 / Ctrl+Alt+4",
        chords: &[
            ca(vk::KEY_2),
            Chord::new(true, true, true, vk::KEY_2),
            ca(vk::KEY_3),
            ca(vk::KEY_4),
        ],
        commands: &[
            "LayoutSideBySide",
            "LayoutStacked",
            "LayoutThreeColumns",
            "LayoutFourGrid",
        ],
    },
    ShortcutEntry {
        action: "Expand session",
        keys: "Ctrl+Shift+Enter",
        chords: &[cs(vk::RETURN)],
        commands: &["ExpandSession"],
    },
    ShortcutEntry {
        action: "Rename tab",
        keys: "Ctrl+Shift+R",
        chords: &[cs(vk::letter('R'))],
        commands: &["RenameTab"],
    },
    ShortcutEntry {
        action: "Jump to next blocked agent",
        keys: "Ctrl+Alt+B",
        chords: &[ca(vk::letter('B'))],
        commands: &["JumpToNextBlocked"],
    },
    ShortcutEntry {
        action: "Toggle sidebar / inspector",
        keys: "Ctrl+Alt+S / Ctrl+Alt+I",
        chords: &[ca(vk::letter('S')), ca(vk::letter('I'))],
        commands: &["ToggleSidebar", "ToggleInspector"],
    },
    ShortcutEntry {
        action: "Show commands (Inspector)",
        keys: "Ctrl+Alt+C",
        chords: &[ca(vk::letter('C'))],
        commands: &["ShowCommands"],
    },
    ShortcutEntry {
        action: "Save selection as command",
        keys: "Ctrl+Shift+S",
        chords: &[cs(vk::letter('S'))],
        commands: &["SaveSelectionAsCommand"],
    },
    ShortcutEntry {
        action: "New section / Open folder",
        keys: "Ctrl+Shift+N / Ctrl+Shift+O",
        chords: &[cs(vk::letter('N')), cs(vk::letter('O'))],
        commands: &["NewSection", "OpenFolder"],
    },
    ShortcutEntry {
        action: "New agent / New worktree",
        keys: "Ctrl+Alt+N / Ctrl+Alt+G",
        chords: &[ca(vk::letter('N')), ca(vk::letter('G'))],
        commands: &["NewAgent", "NewWorktree"],
    },
    ShortcutEntry {
        action: "Sessions window",
        keys: "Ctrl+Alt+H",
        chords: &[ca(vk::letter('H'))],
        commands: &["SessionsWindow"],
    },
    ShortcutEntry {
        action: "Settings",
        keys: "Ctrl+,",
        chords: &[c(vk::OEM_COMMA)],
        commands: &["Settings"],
    },
    ShortcutEntry {
        action: "Copy / Paste / Paste selection",
        keys: "Ctrl+Shift+C / Ctrl+Shift+V / Alt+Shift+V",
        chords: &[
            cs(vk::letter('C')),
            cs(vk::letter('V')),
            Chord::new(false, true, true, vk::letter('V')),
        ],
        commands: &["Copy", "Paste", "PasteSelection"],
    },
    ShortcutEntry {
        action: "Interrupt running process",
        keys: "Ctrl+Shift+.",
        chords: &[cs(vk::OEM_PERIOD)],
        commands: &["Interrupt"],
    },
];

/// Table header for the Shortcuts tab.
pub const SHORTCUT_COLUMNS: [&str; 2] = ["Action", "Shortcut"];

/// One painted Shortcuts tab row: a single chord and the action it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutRow {
    pub action: &'static str,
    pub chord: String,
}

/// Read-only Shortcuts tab rows, one per chord, generated from [`SHORTCUTS`].
pub fn shortcut_rows() -> Vec<ShortcutRow> {
    SHORTCUTS
        .iter()
        .flat_map(|e| {
            e.chords.iter().map(|ch| ShortcutRow {
                action: e.action,
                chord: ch.label(),
            })
        })
        .collect()
}
