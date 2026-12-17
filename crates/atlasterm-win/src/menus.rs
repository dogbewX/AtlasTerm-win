//! Native Win32 menu bar (`HMENU`) and right-click popup menus (spec 09 §2.2).
//!
//! The menu structure is a pure-Rust model ([`menu_bar_model`], [`context_menu_model`])
//! whose items carry a [`MenuCommand`]. Each command has a stable Win32 item id
//! ([`MenuCommand::id`]); `WM_COMMAND` ids are mapped back with [`MenuCommand::from_id`]
//! and dispatched through [`dispatch_menu_id`], so the whole mapping is unit-testable
//! without a window. Only the `#[cfg(windows)]` builders touch Win32.

use atlasterm_core::agents::StopSignal;
use atlasterm_core::theme::AppearanceMode;

/// Every action reachable from the menu bar or a context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuCommand {
    // File
    NewSession,
    NewAgent,
    NewWorktree,
    NewSection,
    OpenFolder,
    ClosePane,
    CloseTab,
    Exit,
    // Edit
    Copy,
    Paste,
    PasteSelection,
    SaveSelectionAsCommand,
    SelectAll,
    ClearScrollback,
    Settings,
    // View
    ToggleSidebar,
    ToggleInspector,
    ShowCommands,
    SessionsWindow,
    AppearanceSystem,
    AppearanceLight,
    AppearanceDark,
    // Section
    NextSection,
    PreviousSection,
    RenameSection,
    SetDefaultFolder,
    RevealInExplorer,
    RemoveSection,
    // Shell
    LayoutSideBySide,
    LayoutStacked,
    LayoutThreeColumns,
    LayoutFourGrid,
    ExpandSession,
    JumpToNextBlocked,
    StopInterrupt,
    StopTerminate,
    StopForceKill,
    // Help
    CheckForUpdates,
    About,
    // Context-menu only
    SplitRight,
    SplitDown,
    MoveToTab,
    RenameTab,
    NewSessionInSection,
    OpenSession,
    RenameSession,
    CloseSession,
    InsertCommand,
    RunCommand,
    CopyCommand,
    SaveAsCommand,
    EditCommand,
    DeleteCommand,
}

/// First Win32 menu item id; ids below are left for the system / other hosts.
pub const MENU_ID_BASE: u32 = 0x1000;

impl MenuCommand {
    /// Every command, in id order. The position is the stable offset from [`MENU_ID_BASE`].
    pub const ALL: &'static [MenuCommand] = &[
        Self::NewSession,
        Self::NewAgent,
        Self::NewWorktree,
        Self::NewSection,
        Self::OpenFolder,
        Self::ClosePane,
        Self::CloseTab,
        Self::Exit,
        Self::Copy,
        Self::Paste,
        Self::PasteSelection,
        Self::SaveSelectionAsCommand,
        Self::SelectAll,
        Self::ClearScrollback,
        Self::Settings,
        Self::ToggleSidebar,
        Self::ToggleInspector,
        Self::ShowCommands,
        Self::SessionsWindow,
        Self::AppearanceSystem,
        Self::AppearanceLight,
        Self::AppearanceDark,
        Self::NextSection,
        Self::PreviousSection,
        Self::RenameSection,
        Self::SetDefaultFolder,
        Self::RevealInExplorer,
        Self::RemoveSection,
        Self::LayoutSideBySide,
        Self::LayoutStacked,
        Self::LayoutThreeColumns,
        Self::LayoutFourGrid,
        Self::ExpandSession,
        Self::JumpToNextBlocked,
        Self::StopInterrupt,
        Self::StopTerminate,
        Self::StopForceKill,
        Self::CheckForUpdates,
        Self::About,
        Self::SplitRight,
        Self::SplitDown,
        Self::MoveToTab,
        Self::RenameTab,
        Self::NewSessionInSection,
        Self::OpenSession,
        Self::RenameSession,
        Self::CloseSession,
        Self::InsertCommand,
        Self::RunCommand,
        Self::CopyCommand,
        Self::SaveAsCommand,
        Self::EditCommand,
        Self::DeleteCommand,
    ];

    /// Stable Win32 menu item id (`WM_COMMAND` low word).
    pub fn id(self) -> u32 {
        let pos = Self::ALL
            .iter()
            .position(|c| *c == self)
            .expect("every MenuCommand is listed in ALL");
        MENU_ID_BASE + pos as u32
    }

    /// Maps a Win32 menu item id back to its command.
    pub fn from_id(id: u32) -> Option<Self> {
        let offset = id.checked_sub(MENU_ID_BASE)?;
        Self::ALL.get(offset as usize).copied()
    }

    /// Default label (without accelerator text).
    pub fn label(self) -> &'static str {
        match self {
            Self::NewSession => "New Session",
            Self::NewAgent => "New Agent…",
            Self::NewWorktree => "New Worktree…",
            Self::NewSection => "New Section…",
            Self::OpenFolder => "Open Folder…",
            Self::ClosePane => "Close Pane",
            Self::CloseTab => "Close Tab",
            Self::Exit => "Exit",
            Self::Copy => "Copy",
            Self::Paste => "Paste",
            Self::PasteSelection => "Paste Selection",
            Self::SaveSelectionAsCommand => "Save Selection as Command…",
            Self::SelectAll => "Select All",
            Self::ClearScrollback => "Clear Scrollback",
            Self::Settings => "Settings…",
            Self::ToggleSidebar => "Toggle Sidebar",
            Self::ToggleInspector => "Toggle Inspector",
            Self::ShowCommands => "Show Commands",
            Self::SessionsWindow => "Sessions Window",
            Self::AppearanceSystem => "System",
            Self::AppearanceLight => "Light",
            Self::AppearanceDark => "Dark",
            Self::NextSection => "Next Section",
            Self::PreviousSection => "Previous Section",
            Self::RenameSection => "Rename Section…",
            Self::SetDefaultFolder => "Set Default Folder…",
            Self::RevealInExplorer => "Reveal in Explorer",
            Self::RemoveSection => "Remove Section…",
            Self::LayoutSideBySide => "2 Side by Side",
            Self::LayoutStacked => "2 Stacked",
            Self::LayoutThreeColumns => "3 Columns",
            Self::LayoutFourGrid => "4 Grid",
            Self::ExpandSession => "Expand Session",
            Self::JumpToNextBlocked => "Jump to Next Blocked Agent",
            Self::StopInterrupt => "Interrupt",
            Self::StopTerminate => "Terminate",
            Self::StopForceKill => "Force Kill",
            Self::CheckForUpdates => "Check for Updates…",
            Self::About => "About AtlasTerm",
            Self::SplitRight => "Split Right",
            Self::SplitDown => "Split Down",
            Self::MoveToTab => "Move to Tab",
            Self::RenameTab => "Rename Tab",
            Self::NewSessionInSection => "New Session Here",
            Self::OpenSession => "Open",
            Self::RenameSession => "Rename…",
            Self::CloseSession => "Close",
            Self::InsertCommand => "Insert",
            Self::RunCommand => "Run",
            Self::CopyCommand => "Copy Command",
            Self::SaveAsCommand => "Save as Command…",
            Self::EditCommand => "Edit…",
            Self::DeleteCommand => "Delete",
        }
    }

    /// Accelerator text shown right-aligned in the menu (Windows keymap, ARCHITECTURE §4.5).
    /// The key handling itself lives in the app's shortcut router.
    pub fn accelerator(self) -> Option<&'static str> {
        Some(match self {
            Self::NewSession => "Ctrl+Shift+T",
            Self::NewAgent => "Ctrl+Alt+N",
            Self::NewWorktree => "Ctrl+Alt+G",
            Self::NewSection => "Ctrl+Shift+N",
            Self::OpenFolder => "Ctrl+Shift+O",
            Self::ClosePane => "Ctrl+Shift+W",
            Self::CloseTab => "Ctrl+Alt+W",
            Self::Copy => "Ctrl+Shift+C",
            Self::Paste => "Ctrl+Shift+V",
            Self::PasteSelection => "Alt+Shift+V",
            Self::SaveSelectionAsCommand => "Ctrl+Shift+S",
            Self::Settings => "Ctrl+,",
            Self::ToggleSidebar => "Ctrl+Alt+S",
            Self::ToggleInspector => "Ctrl+Alt+I",
            Self::ShowCommands => "Ctrl+Alt+C",
            Self::SessionsWindow => "Ctrl+Alt+H",
            Self::NextSection => "Ctrl+Alt+Down",
            Self::PreviousSection => "Ctrl+Alt+Up",
            Self::LayoutSideBySide => "Ctrl+Alt+2",
            Self::LayoutStacked => "Ctrl+Alt+Shift+2",
            Self::LayoutThreeColumns => "Ctrl+Alt+3",
            Self::LayoutFourGrid => "Ctrl+Alt+4",
            Self::ExpandSession => "Ctrl+Shift+Enter",
            Self::JumpToNextBlocked => "Ctrl+Alt+B",
            Self::StopInterrupt => "Ctrl+Shift+.",
            Self::RenameTab => "Ctrl+Shift+R",
            _ => return None,
        })
    }

    /// Stop Process signal carried by the command, if any.
    pub fn stop_signal(self) -> Option<StopSignal> {
        match self {
            Self::StopInterrupt => Some(StopSignal::Interrupt),
            Self::StopTerminate => Some(StopSignal::Terminate),
            Self::StopForceKill => Some(StopSignal::Kill),
            _ => None,
        }
    }

    /// Appearance chosen by the command, if any.
    pub fn appearance(self) -> Option<AppearanceMode> {
        match self {
            Self::AppearanceSystem => Some(AppearanceMode::System),
            Self::AppearanceLight => Some(AppearanceMode::Light),
            Self::AppearanceDark => Some(AppearanceMode::Dark),
            _ => None,
        }
    }
}

/// Maps a `WM_COMMAND` id to its [`MenuCommand`] and hands it to `handler`.
/// Returns `false` (handler not called) for ids that are not menu commands.
pub fn dispatch_menu_id<F: FnMut(MenuCommand)>(id: u32, mut handler: F) -> bool {
    match MenuCommand::from_id(id) {
        Some(cmd) => {
            handler(cmd);
            true
        }
        None => false,
    }
}

/// One entry of a menu model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    Item {
        command: MenuCommand,
        label: String,
        enabled: bool,
        checked: bool,
    },
    Separator,
    Submenu {
        label: String,
        enabled: bool,
        items: Vec<MenuEntry>,
    },
}

impl MenuEntry {
    /// An enabled, unchecked item with the command's default label.
    pub fn item(command: MenuCommand) -> Self {
        Self::Item {
            command,
            label: command.label().to_string(),
            enabled: true,
            checked: false,
        }
    }

    fn with_enabled(mut self, value: bool) -> Self {
        if let Self::Item { enabled, .. } | Self::Submenu { enabled, .. } = &mut self {
            *enabled = value;
        }
        self
    }

    fn with_checked(mut self, value: bool) -> Self {
        if let Self::Item { checked, .. } = &mut self {
            *checked = value;
        }
        self
    }

    /// Win32 menu text: label plus `\t<accelerator>` when the command has one.
    pub fn win32_text(&self) -> String {
        match self {
            Self::Item { command, label, .. } => match command.accelerator() {
                Some(accel) => format!("{label}\t{accel}"),
                None => label.clone(),
            },
            Self::Submenu { label, .. } => label.clone(),
            Self::Separator => String::new(),
        }
    }

    /// Depth-first list of every command in this entry (submenus included).
    pub fn commands(&self) -> Vec<MenuCommand> {
        match self {
            Self::Item { command, .. } => vec![*command],
            Self::Separator => Vec::new(),
            Self::Submenu { items, .. } => items.iter().flat_map(|e| e.commands()).collect(),
        }
    }
}

/// A top-level menu bar entry (`File`, `Edit`, …).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopMenu {
    pub title: &'static str,
    pub items: Vec<MenuEntry>,
}

/// Dynamic state the menu bar reflects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MenuBarState {
    /// Foreground processes running in the focused pane (0 = shell at its prompt).
    pub foreground_process_count: usize,
    pub appearance: AppearanceMode,
    /// Agents currently blocked (enables *Jump to Next Blocked Agent*).
    pub blocked_count: usize,
}

/// Stop Process submenu label carrying the foreground process count.
pub fn stop_process_label(count: usize) -> String {
    match count {
        0 => "Stop Process".to_string(),
        1 => "Stop Process (1 process)".to_string(),
        n => format!("Stop Process ({n} processes)"),
    }
}

/// The `Stop Process ▸` submenu, disabled when nothing is running.
pub fn stop_process_submenu(count: usize) -> MenuEntry {
    MenuEntry::Submenu {
        label: stop_process_label(count),
        enabled: count > 0,
        items: vec![
            MenuEntry::item(MenuCommand::StopInterrupt),
            MenuEntry::item(MenuCommand::StopTerminate),
            MenuEntry::item(MenuCommand::StopForceKill),
        ],
    }
}

/// The main window's menu bar: File, Edit, View, Section, Shell, Help.
pub fn menu_bar_model(state: &MenuBarState) -> Vec<TopMenu> {
    use MenuCommand as C;
    let item = MenuEntry::item;
    let appearance = |cmd: C| item(cmd).with_checked(cmd.appearance() == Some(state.appearance));
    vec![
        TopMenu {
            title: "&File",
            items: vec![
                item(C::NewSession),
                item(C::NewAgent),
                item(C::NewWorktree),
                item(C::NewSection),
                item(C::OpenFolder),
                MenuEntry::Separator,
                item(C::ClosePane),
                item(C::CloseTab),
                MenuEntry::Separator,
                item(C::Exit),
            ],
        },
        TopMenu {
            title: "&Edit",
            items: vec![
                item(C::Copy),
                item(C::Paste),
                item(C::PasteSelection),
                item(C::SaveSelectionAsCommand),
                MenuEntry::Separator,
                item(C::SelectAll),
                item(C::ClearScrollback),
                MenuEntry::Separator,
                item(C::Settings),
            ],
        },
        TopMenu {
            title: "&View",
            items: vec![
                item(C::ToggleSidebar),
                item(C::ToggleInspector),
                item(C::ShowCommands),
                item(C::SessionsWindow),
                MenuEntry::Separator,
                MenuEntry::Submenu {
                    label: "Appearance".to_string(),
                    enabled: true,
                    items: vec![
                        appearance(C::AppearanceSystem),
                        appearance(C::AppearanceLight),
                        appearance(C::AppearanceDark),
                    ],
                },
            ],
        },
        TopMenu {
            title: "&Section",
            items: vec![
                item(C::NextSection),
                item(C::PreviousSection),
                MenuEntry::Separator,
                item(C::RenameSection),
                item(C::SetDefaultFolder),
                item(C::RevealInExplorer),
                MenuEntry::Separator,
                item(C::RemoveSection),
            ],
        },
        TopMenu {
            title: "S&hell",
            items: vec![
                MenuEntry::Submenu {
                    label: "Layout".to_string(),
                    enabled: true,
                    items: vec![
                        item(C::LayoutSideBySide),
                        item(C::LayoutStacked),
                        item(C::LayoutThreeColumns),
                        item(C::LayoutFourGrid),
                        MenuEntry::Separator,
                        item(C::ExpandSession),
                    ],
                },
                item(C::JumpToNextBlocked).with_enabled(state.blocked_count > 0),
                MenuEntry::Separator,
                stop_process_submenu(state.foreground_process_count),
            ],
        },
        TopMenu {
            title: "&Help",
            items: vec![item(C::CheckForUpdates), MenuEntry::Separator, item(C::About)],
        },
    ]
}

/// What was right-clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuKind {
    TerminalPane {
        has_selection: bool,
        foreground_process_count: usize,
    },
    Tab,
    SidebarSection,
    SidebarSession,
    SavedCommand,
    HistoryCommand,
}

/// Right-click popup menu model for a target.
pub fn context_menu_model(kind: ContextMenuKind) -> Vec<MenuEntry> {
    use MenuCommand as C;
    let item = MenuEntry::item;
    match kind {
        ContextMenuKind::TerminalPane {
            has_selection,
            foreground_process_count,
        } => vec![
            item(C::Copy).with_enabled(has_selection),
            item(C::Paste),
            item(C::PasteSelection),
            item(C::SaveSelectionAsCommand).with_enabled(has_selection),
            MenuEntry::Separator,
            item(C::SelectAll),
            item(C::ClearScrollback),
            MenuEntry::Separator,
            item(C::SplitRight),
            item(C::SplitDown),
            item(C::MoveToTab),
            MenuEntry::Separator,
            stop_process_submenu(foreground_process_count),
            MenuEntry::Separator,
            item(C::ClosePane),
        ],
        ContextMenuKind::Tab => vec![
            item(C::RenameTab),
            item(C::NewSession),
            MenuEntry::Separator,
            item(C::CloseTab),
        ],
        ContextMenuKind::SidebarSection => vec![
            item(C::NewSessionInSection),
            MenuEntry::Separator,
            item(C::RenameSection),
            item(C::SetDefaultFolder),
            item(C::RevealInExplorer),
            MenuEntry::Separator,
            item(C::RemoveSection),
        ],
        ContextMenuKind::SidebarSession => vec![
            item(C::OpenSession),
            item(C::RenameSession),
            MenuEntry::Separator,
            item(C::CloseSession),
        ],
        ContextMenuKind::SavedCommand => vec![
            item(C::InsertCommand),
            item(C::RunCommand),
            item(C::CopyCommand),
            MenuEntry::Separator,
            item(C::EditCommand),
            item(C::DeleteCommand),
        ],
        ContextMenuKind::HistoryCommand => vec![
            item(C::InsertCommand),
            item(C::RunCommand),
            item(C::CopyCommand),
            MenuEntry::Separator,
            item(C::SaveAsCommand),
        ],
    }
}

/// A popup row with a caller-chosen Win32 id (used for menus whose rows are not
/// [`MenuCommand`]s, such as the tray menu).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawMenuItem {
    Item { id: u32, label: String, enabled: bool },
    Separator,
}

#[cfg(windows)]
pub use win32::*;

#[cfg(windows)]
mod win32 {
    use super::{MenuBarState, MenuCommand, MenuEntry, RawMenuItem, TopMenu};
    use anyhow::{Context, Result};
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateMenu, CreatePopupMenu, DestroyMenu, DrawMenuBar, GetMenu, PostMessageW,
        SetForegroundWindow, SetMenu, TrackPopupMenuEx, HMENU, MENU_ITEM_FLAGS, MF_CHECKED,
        MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_NULL,
    };

    fn append_entries(menu: HMENU, entries: &[MenuEntry]) -> Result<()> {
        for entry in entries {
            match entry {
                MenuEntry::Separator => unsafe {
                    AppendMenuW(menu, MF_SEPARATOR, 0, None).context("AppendMenuW separator")?;
                },
                MenuEntry::Item {
                    command,
                    enabled,
                    checked,
                    ..
                } => {
                    let mut flags: MENU_ITEM_FLAGS = MF_STRING;
                    if !enabled {
                        flags |= MF_GRAYED;
                    }
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    let text = HSTRING::from(entry.win32_text());
                    unsafe {
                        AppendMenuW(menu, flags, command.id() as usize, &text)
                            .context("AppendMenuW item")?;
                    }
                }
                MenuEntry::Submenu { enabled, items, .. } => {
                    let sub = build_popup_menu(items)?;
                    let mut flags = MF_POPUP | MF_STRING;
                    if !enabled {
                        flags |= MF_GRAYED;
                    }
                    let text = HSTRING::from(entry.win32_text());
                    unsafe {
                        if let Err(err) = AppendMenuW(menu, flags, sub.0 as usize, &text) {
                            let _ = DestroyMenu(sub);
                            return Err(err).context("AppendMenuW submenu");
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Builds a popup `HMENU` (caller owns it; destroy with `DestroyMenu`).
    pub fn build_popup_menu(entries: &[MenuEntry]) -> Result<HMENU> {
        let menu = unsafe { CreatePopupMenu() }.context("CreatePopupMenu")?;
        if let Err(err) = append_entries(menu, entries) {
            unsafe {
                let _ = DestroyMenu(menu);
            }
            return Err(err);
        }
        Ok(menu)
    }

    /// Builds a top-level menu bar `HMENU` from the model.
    pub fn build_menu_bar(menus: &[TopMenu]) -> Result<HMENU> {
        let bar = unsafe { CreateMenu() }.context("CreateMenu")?;
        let entries: Vec<MenuEntry> = menus
            .iter()
            .map(|m| MenuEntry::Submenu {
                label: m.title.to_string(),
                enabled: true,
                items: m.items.clone(),
            })
            .collect();
        if let Err(err) = append_entries(bar, &entries) {
            unsafe {
                let _ = DestroyMenu(bar);
            }
            return Err(err);
        }
        Ok(bar)
    }

    /// Builds the menu bar for `state` and attaches it to `hwnd`, destroying the old one.
    /// Call again whenever [`MenuBarState`] changes (e.g. the Stop Process count).
    pub fn set_menu_bar(hwnd: isize, state: &MenuBarState) -> Result<()> {
        let hwnd = HWND(hwnd as *mut _);
        let bar = build_menu_bar(&super::menu_bar_model(state))?;
        unsafe {
            let old = GetMenu(hwnd);
            if let Err(err) = SetMenu(hwnd, bar) {
                let _ = DestroyMenu(bar);
                return Err(err).context("SetMenu");
            }
            if !old.is_invalid() {
                let _ = DestroyMenu(old);
            }
            let _ = DrawMenuBar(hwnd);
        }
        Ok(())
    }

    /// Shows `menu` at screen `(x, y)`, destroys it and returns the chosen item id.
    /// Brings `hwnd` to the foreground first so the menu dismisses on outside clicks.
    fn track_and_destroy(hwnd: HWND, menu: HMENU, x: i32, y: i32) -> Option<u32> {
        let chosen = unsafe {
            let _ = SetForegroundWindow(hwnd);
            let id = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, hwnd, None);
            let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            id.0
        };
        (chosen > 0).then_some(chosen as u32)
    }

    /// Shows `entries` as a popup at screen `(x, y)` and returns the chosen item id.
    pub fn track_popup_id(hwnd: isize, entries: &[MenuEntry], x: i32, y: i32) -> Result<Option<u32>> {
        let menu = build_popup_menu(entries)?;
        Ok(track_and_destroy(HWND(hwnd as *mut _), menu, x, y))
    }

    /// Shows raw-id rows as a popup at screen `(x, y)` and returns the chosen id.
    pub fn track_raw_popup_id(
        hwnd: isize,
        items: &[RawMenuItem],
        x: i32,
        y: i32,
    ) -> Result<Option<u32>> {
        let menu = unsafe { CreatePopupMenu() }.context("CreatePopupMenu")?;
        for item in items {
            let appended = match item {
                RawMenuItem::Separator => unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, None) },
                RawMenuItem::Item { id, label, enabled } => {
                    let flags = if *enabled { MF_STRING } else { MF_STRING | MF_GRAYED };
                    unsafe { AppendMenuW(menu, flags, *id as usize, &HSTRING::from(label.as_str())) }
                }
            };
            if let Err(err) = appended {
                unsafe {
                    let _ = DestroyMenu(menu);
                }
                return Err(err).context("AppendMenuW");
            }
        }
        Ok(track_and_destroy(HWND(hwnd as *mut _), menu, x, y))
    }

    /// Shows a context menu and maps the selection to a [`MenuCommand`].
    pub fn track_context_menu(
        hwnd: isize,
        entries: &[MenuEntry],
        x: i32,
        y: i32,
    ) -> Result<Option<MenuCommand>> {
        Ok(track_popup_id(hwnd, entries, x, y)?.and_then(MenuCommand::from_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for cmd in MenuCommand::ALL {
            assert!(seen.insert(cmd.id()));
            assert_eq!(MenuCommand::from_id(cmd.id()), Some(*cmd));
        }
        assert_eq!(MenuCommand::from_id(0), None);
        assert_eq!(MenuCommand::from_id(MENU_ID_BASE + MenuCommand::ALL.len() as u32), None);
    }

    #[test]
    fn every_menu_bar_item_dispatches_its_command() {
        let bar = menu_bar_model(&MenuBarState::default());
        let titles: Vec<_> = bar.iter().map(|m| m.title.replace('&', "")).collect();
        assert_eq!(titles, ["File", "Edit", "View", "Section", "Shell", "Help"]);
        let commands: Vec<MenuCommand> =
            bar.iter().flat_map(|m| m.items.iter().flat_map(|e| e.commands())).collect();
        assert_eq!(commands.len(), 39);
        for cmd in commands {
            let mut got = None;
            assert!(dispatch_menu_id(cmd.id(), |c| got = Some(c)));
            assert_eq!(got, Some(cmd));
        }
        assert!(!dispatch_menu_id(1, |_| panic!("unexpected dispatch")));
    }

    #[test]
    fn stop_process_label_carries_count() {
        assert_eq!(stop_process_label(0), "Stop Process");
        assert_eq!(stop_process_label(1), "Stop Process (1 process)");
        assert_eq!(stop_process_label(3), "Stop Process (3 processes)");
        let MenuEntry::Submenu { enabled, .. } = stop_process_submenu(0) else {
            panic!("submenu expected");
        };
        assert!(!enabled);
    }

    #[test]
    fn accelerator_text_follows_windows_keymap() {
        assert_eq!(MenuEntry::item(MenuCommand::NewSession).win32_text(), "New Session\tCtrl+Shift+T");
        assert_eq!(MenuCommand::LayoutStacked.accelerator(), Some("Ctrl+Alt+Shift+2"));
        assert_eq!(MenuCommand::StopInterrupt.accelerator(), Some("Ctrl+Shift+."));
        assert_eq!(MenuCommand::Exit.accelerator(), None);
    }

    #[test]
    fn appearance_item_is_checked() {
        let state = MenuBarState {
            appearance: AppearanceMode::Dark,
            ..MenuBarState::default()
        };
        let view = &menu_bar_model(&state)[2];
        let MenuEntry::Submenu { items, .. } = view.items.last().unwrap() else {
            panic!("appearance submenu expected");
        };
        let checked: Vec<_> = items
            .iter()
            .filter_map(|e| match e {
                MenuEntry::Item { command, checked: true, .. } => Some(*command),
                _ => None,
            })
            .collect();
        assert_eq!(checked, [MenuCommand::AppearanceDark]);
    }

    #[test]
    fn context_menus_only_use_known_commands() {
        for kind in [
            ContextMenuKind::TerminalPane {
                has_selection: false,
                foreground_process_count: 2,
            },
            ContextMenuKind::Tab,
            ContextMenuKind::SidebarSection,
            ContextMenuKind::SidebarSession,
            ContextMenuKind::SavedCommand,
            ContextMenuKind::HistoryCommand,
        ] {
            let entries = context_menu_model(kind);
            assert!(!entries.is_empty());
            for cmd in entries.iter().flat_map(|e| e.commands()) {
                assert_eq!(MenuCommand::from_id(cmd.id()), Some(cmd));
            }
        }
    }
}
