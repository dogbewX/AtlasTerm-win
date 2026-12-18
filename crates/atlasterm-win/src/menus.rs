//! Native Win32 menu bar (`HMENU`) and right-click popup menus (spec 09 §2.2).
//!
//! The menu structure is a pure-Rust model ([`menu_bar`], [`context_menu`]) of
//! [`MenuNode`]s whose items carry a stable Win32 item id ([`MenuCommand::id`]).
//! `WM_COMMAND` ids are mapped back with [`MenuCommand::from_id`] and dispatched through
//! [`dispatch_menu_id`], so the whole mapping is unit-testable without a window. Only the
//! `#[cfg(windows)]` builders touch Win32.

use std::hash::{Hash, Hasher};

use atlasterm_core::agents::StopSignal;
use atlasterm_core::theme::AppearanceMode;

/// Every action reachable from the menu bar or a context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    Appearance(AppearanceMode),
    // Section
    NextSection,
    PreviousSection,
    RenameSection,
    SetDefaultFolder,
    RevealInExplorer,
    RemoveSection,
    /// Remove the right-clicked worktree section's git worktree (`Remove Worktree…`).
    RemoveWorktree,
    // Shell
    LayoutSideBySide,
    LayoutStacked,
    LayoutThreeColumns,
    LayoutFourGrid,
    ExpandSession,
    JumpToNextBlocked,
    StopProcess(StopSignal),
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

// `StopSignal` / `AppearanceMode` are not `Hash`; the id is unique per command.
impl Hash for MenuCommand {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id().hash(state);
    }
}

/// First Win32 menu item id; ids below are left for the system / other hosts.
pub const MENU_ID_BASE: u16 = 0x1000;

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
        Self::Appearance(AppearanceMode::System),
        Self::Appearance(AppearanceMode::Light),
        Self::Appearance(AppearanceMode::Dark),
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
        Self::StopProcess(StopSignal::Interrupt),
        Self::StopProcess(StopSignal::Terminate),
        Self::StopProcess(StopSignal::Kill),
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
        Self::RemoveWorktree,
    ];

    /// Stable Win32 menu item id (`WM_COMMAND` low word).
    pub fn id(self) -> u16 {
        let pos = Self::ALL
            .iter()
            .position(|c| *c == self)
            .expect("every MenuCommand is listed in ALL");
        MENU_ID_BASE + pos as u16
    }

    /// Maps a Win32 menu item id back to its command.
    pub fn from_id(id: u16) -> Option<Self> {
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
            Self::Appearance(AppearanceMode::System) => "System",
            Self::Appearance(AppearanceMode::Light) => "Light",
            Self::Appearance(AppearanceMode::Dark) => "Dark",
            Self::NextSection => "Next Section",
            Self::PreviousSection => "Previous Section",
            Self::RenameSection => "Rename Section…",
            Self::SetDefaultFolder => "Set Default Folder…",
            Self::RevealInExplorer => "Reveal in Explorer",
            Self::RemoveSection => "Remove Section…",
            Self::RemoveWorktree => "Remove Worktree…",
            Self::LayoutSideBySide => "2 Side by Side",
            Self::LayoutStacked => "2 Stacked",
            Self::LayoutThreeColumns => "3 Columns",
            Self::LayoutFourGrid => "4 Grid",
            Self::ExpandSession => "Expand Session",
            Self::JumpToNextBlocked => "Jump to Next Blocked Agent",
            Self::StopProcess(StopSignal::Interrupt) => "Interrupt",
            Self::StopProcess(StopSignal::Terminate) => "Terminate",
            Self::StopProcess(StopSignal::Kill) => "Force Kill",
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
            Self::StopProcess(StopSignal::Interrupt) => "Ctrl+Shift+.",
            Self::RenameTab => "Ctrl+Shift+R",
            _ => return None,
        })
    }
}

/// Maps a `WM_COMMAND` id to its [`MenuCommand`] and hands it to `handler`.
/// Returns `false` (handler not called) for ids that are not menu commands.
pub fn dispatch_menu_id(id: u16, mut handler: impl FnMut(MenuCommand)) -> bool {
    match MenuCommand::from_id(id) {
        Some(cmd) => {
            handler(cmd);
            true
        }
        None => false,
    }
}

/// One clickable menu row.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem {
    /// `WM_COMMAND` id ([`MenuCommand::id`]); never 0.
    pub id: u16,
    /// Display text without the accelerator (`&` mnemonics allowed).
    pub label: String,
    /// Accelerator text, e.g. `Ctrl+Shift+T`.
    pub accelerator: Option<String>,
    pub enabled: bool,
    pub checked: bool,
}

impl MenuItem {
    /// An enabled, unchecked row with the command's default label and accelerator.
    pub fn new(command: MenuCommand) -> Self {
        Self {
            id: command.id(),
            label: command.label().to_string(),
            accelerator: command.accelerator().map(str::to_string),
            enabled: true,
            checked: false,
        }
    }

    fn enabled(mut self, value: bool) -> Self {
        self.enabled = value;
        self
    }

    fn checked(mut self, value: bool) -> Self {
        self.checked = value;
        self
    }

    /// Win32 menu text: label plus `\t<accelerator>` when there is one.
    pub fn win32_text(&self) -> String {
        match &self.accelerator {
            Some(accel) => format!("{}\t{accel}", self.label),
            None => self.label.clone(),
        }
    }
}

/// One entry of a menu model.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuNode {
    Item(MenuItem),
    Separator,
    Submenu { label: String, children: Vec<MenuNode> },
}

fn item(command: MenuCommand) -> MenuNode {
    MenuNode::Item(MenuItem::new(command))
}

fn submenu(label: &str, children: Vec<MenuNode>) -> MenuNode {
    MenuNode::Submenu {
        label: label.to_string(),
        children,
    }
}

/// Dynamic state the menus reflect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MenuBarState {
    /// Foreground processes running in the focused pane (0 = shell at its prompt).
    pub foreground_process_count: usize,
    /// Checked item in View ▸ Appearance.
    pub appearance: AppearanceMode,
    /// Agents currently blocked (enables *Jump to Next Blocked Agent*).
    pub blocked_count: usize,
    /// The right-clicked terminal pane has a selection (enables Copy / Save Selection).
    pub has_selection: bool,
    /// The right-clicked command row is a saved command (Edit / Delete) rather than a
    /// history row (Save as Command).
    pub command_row_saved: bool,
    /// The right-clicked section is a git worktree (adds *Remove Worktree…*).
    pub section_is_worktree: bool,
}

/// ` (N processes)` suffix for Stop Process labels; empty when nothing is running.
fn process_count_suffix(count: usize) -> String {
    match count {
        0 => String::new(),
        1 => " (1 process)".to_string(),
        n => format!(" ({n} processes)"),
    }
}

/// Stop Process submenu label carrying the foreground process count.
pub fn stop_process_label(count: usize) -> String {
    format!("Stop Process{}", process_count_suffix(count))
}

/// The `Stop Process ▸` submenu. Each signal row carries the foreground process count and
/// is disabled when nothing is running.
pub fn stop_process_submenu(count: usize) -> MenuNode {
    let suffix = process_count_suffix(count);
    let children = [StopSignal::Interrupt, StopSignal::Terminate, StopSignal::Kill]
        .into_iter()
        .map(|signal| {
            let mut row = MenuItem::new(MenuCommand::StopProcess(signal)).enabled(count > 0);
            row.label.push_str(&suffix);
            MenuNode::Item(row)
        })
        .collect();
    MenuNode::Submenu {
        label: stop_process_label(count),
        children,
    }
}

/// The main window's menu bar: one top-level submenu each for File, Edit, View, Section,
/// Shell and Help.
pub fn menu_bar(state: &MenuBarState) -> Vec<MenuNode> {
    use MenuCommand as C;
    let appearance = |mode: AppearanceMode| {
        MenuNode::Item(MenuItem::new(C::Appearance(mode)).checked(mode == state.appearance))
    };
    vec![
        submenu(
            "&File",
            vec![
                item(C::NewSession),
                item(C::NewAgent),
                item(C::NewWorktree),
                item(C::NewSection),
                item(C::OpenFolder),
                MenuNode::Separator,
                item(C::ClosePane),
                item(C::CloseTab),
                MenuNode::Separator,
                item(C::Exit),
            ],
        ),
        submenu(
            "&Edit",
            vec![
                item(C::Copy),
                item(C::Paste),
                item(C::PasteSelection),
                item(C::SaveSelectionAsCommand),
                MenuNode::Separator,
                item(C::SelectAll),
                item(C::ClearScrollback),
                MenuNode::Separator,
                item(C::Settings),
            ],
        ),
        submenu(
            "&View",
            vec![
                item(C::ToggleSidebar),
                item(C::ToggleInspector),
                item(C::ShowCommands),
                item(C::SessionsWindow),
                MenuNode::Separator,
                submenu(
                    "Appearance",
                    vec![
                        appearance(AppearanceMode::System),
                        appearance(AppearanceMode::Light),
                        appearance(AppearanceMode::Dark),
                    ],
                ),
            ],
        ),
        submenu(
            "&Section",
            vec![
                item(C::NextSection),
                item(C::PreviousSection),
                MenuNode::Separator,
                item(C::RenameSection),
                item(C::SetDefaultFolder),
                item(C::RevealInExplorer),
                MenuNode::Separator,
                item(C::RemoveSection),
            ],
        ),
        submenu(
            "S&hell",
            vec![
                submenu(
                    "Layout",
                    vec![
                        item(C::LayoutSideBySide),
                        item(C::LayoutStacked),
                        item(C::LayoutThreeColumns),
                        item(C::LayoutFourGrid),
                        MenuNode::Separator,
                        item(C::ExpandSession),
                    ],
                ),
                MenuNode::Item(
                    MenuItem::new(C::JumpToNextBlocked).enabled(state.blocked_count > 0),
                ),
                MenuNode::Separator,
                stop_process_submenu(state.foreground_process_count),
            ],
        ),
        submenu(
            "&Help",
            vec![item(C::CheckForUpdates), MenuNode::Separator, item(C::About)],
        ),
    ]
}

/// What was right-clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuKind {
    TerminalPane,
    Tab,
    SidebarSection,
    /// A session or layout row in the sidebar.
    SidebarSession,
    /// A saved or history row in the Inspector's Commands tab.
    CommandRow,
}

/// Right-click popup menu model for a target.
pub fn context_menu(kind: ContextMenuKind, state: &MenuBarState) -> Vec<MenuNode> {
    use MenuCommand as C;
    match kind {
        ContextMenuKind::TerminalPane => vec![
            MenuNode::Item(MenuItem::new(C::Copy).enabled(state.has_selection)),
            item(C::Paste),
            item(C::PasteSelection),
            MenuNode::Item(MenuItem::new(C::SaveSelectionAsCommand).enabled(state.has_selection)),
            MenuNode::Separator,
            item(C::SelectAll),
            item(C::ClearScrollback),
            MenuNode::Separator,
            item(C::SplitRight),
            item(C::SplitDown),
            item(C::MoveToTab),
            MenuNode::Separator,
            stop_process_submenu(state.foreground_process_count),
            MenuNode::Separator,
            item(C::ClosePane),
        ],
        ContextMenuKind::Tab => vec![
            item(C::RenameTab),
            item(C::NewSession),
            MenuNode::Separator,
            item(C::CloseTab),
        ],
        ContextMenuKind::SidebarSection => vec![
            item(C::NewSessionInSection),
            MenuNode::Separator,
            item(C::RenameSection),
            item(C::SetDefaultFolder),
            item(C::RevealInExplorer),
            MenuNode::Separator,
            item(C::RemoveSection),
        ]
        .into_iter()
        .chain(state.section_is_worktree.then(|| item(C::RemoveWorktree)))
        .collect(),
        ContextMenuKind::SidebarSession => vec![
            item(C::OpenSession),
            item(C::RenameSession),
            MenuNode::Separator,
            item(C::CloseSession),
        ],
        ContextMenuKind::CommandRow => {
            let mut nodes = vec![
                item(C::InsertCommand),
                item(C::RunCommand),
                item(C::CopyCommand),
                MenuNode::Separator,
            ];
            if state.command_row_saved {
                nodes.extend([item(C::EditCommand), item(C::DeleteCommand)]);
            } else {
                nodes.push(item(C::SaveAsCommand));
            }
            nodes
        }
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
    use super::{MenuBarState, MenuCommand, MenuNode, RawMenuItem};
    use anyhow::{Context, Result};
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateMenu, CreatePopupMenu, DestroyMenu, DrawMenuBar, GetMenu, PostMessageW,
        SetForegroundWindow, SetMenu, TrackPopupMenuEx, HMENU, MENU_ITEM_FLAGS, MF_CHECKED,
        MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_NULL,
    };

    fn append_nodes(menu: HMENU, nodes: &[MenuNode]) -> Result<()> {
        for node in nodes {
            match node {
                MenuNode::Separator => unsafe {
                    AppendMenuW(menu, MF_SEPARATOR, 0, None).context("AppendMenuW separator")?;
                },
                MenuNode::Item(item) => {
                    let mut flags: MENU_ITEM_FLAGS = MF_STRING;
                    if !item.enabled {
                        flags |= MF_GRAYED;
                    }
                    if item.checked {
                        flags |= MF_CHECKED;
                    }
                    let text = HSTRING::from(item.win32_text());
                    unsafe {
                        AppendMenuW(menu, flags, item.id as usize, &text)
                            .context("AppendMenuW item")?;
                    }
                }
                MenuNode::Submenu { label, children } => {
                    let sub = build_popup_menu(children)?;
                    let text = HSTRING::from(label.as_str());
                    unsafe {
                        if let Err(err) =
                            AppendMenuW(menu, MF_POPUP | MF_STRING, sub.0 as usize, &text)
                        {
                            let _ = DestroyMenu(sub);
                            return Err(err).context("AppendMenuW submenu");
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn fill_or_destroy(menu: HMENU, nodes: &[MenuNode]) -> Result<HMENU> {
        if let Err(err) = append_nodes(menu, nodes) {
            unsafe {
                let _ = DestroyMenu(menu);
            }
            return Err(err);
        }
        Ok(menu)
    }

    /// Builds a popup `HMENU` (caller owns it; destroy with `DestroyMenu`).
    pub fn build_popup_menu(nodes: &[MenuNode]) -> Result<HMENU> {
        let menu = unsafe { CreatePopupMenu() }.context("CreatePopupMenu")?;
        fill_or_destroy(menu, nodes)
    }

    /// Builds a top-level menu bar `HMENU` from [`super::menu_bar`] nodes.
    pub fn build_menu_bar(nodes: &[MenuNode]) -> Result<HMENU> {
        let bar = unsafe { CreateMenu() }.context("CreateMenu")?;
        fill_or_destroy(bar, nodes)
    }

    /// Builds the menu bar for `state` and attaches it to `hwnd`, destroying the old one.
    /// Call again whenever [`MenuBarState`] changes (e.g. the Stop Process count).
    pub fn set_menu_bar(hwnd: isize, state: &MenuBarState) -> Result<()> {
        let hwnd = HWND(hwnd as *mut _);
        let bar = build_menu_bar(&super::menu_bar(state))?;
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

    /// Shows a context menu (`CreatePopupMenu` + `TrackPopupMenuEx`) at screen `(x, y)` and
    /// maps the selection to a [`MenuCommand`].
    pub fn track_context_menu(
        hwnd: isize,
        nodes: &[MenuNode],
        x: i32,
        y: i32,
    ) -> Result<Option<MenuCommand>> {
        let menu = build_popup_menu(nodes)?;
        Ok(track_and_destroy(HWND(hwnd as *mut _), menu, x, y)
            .and_then(|id| u16::try_from(id).ok())
            .and_then(MenuCommand::from_id))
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
        assert_eq!(MenuCommand::from_id(MENU_ID_BASE + MenuCommand::ALL.len() as u16), None);
    }

    #[test]
    fn stop_process_label_carries_count() {
        assert_eq!(stop_process_label(0), "Stop Process");
        assert_eq!(stop_process_label(1), "Stop Process (1 process)");
        assert_eq!(stop_process_label(3), "Stop Process (3 processes)");
    }

    #[test]
    fn accelerator_text_follows_windows_keymap() {
        assert_eq!(MenuItem::new(MenuCommand::NewSession).win32_text(), "New Session\tCtrl+Shift+T");
        assert_eq!(MenuCommand::LayoutStacked.accelerator(), Some("Ctrl+Alt+Shift+2"));
        assert_eq!(MenuCommand::Exit.accelerator(), None);
    }

    #[test]
    fn command_row_menu_depends_on_saved_state() {
        let ids = |saved: bool| -> Vec<u16> {
            let state = MenuBarState {
                command_row_saved: saved,
                ..MenuBarState::default()
            };
            context_menu(ContextMenuKind::CommandRow, &state)
                .iter()
                .filter_map(|n| match n {
                    MenuNode::Item(i) => Some(i.id),
                    _ => None,
                })
                .collect()
        };
        assert!(ids(true).contains(&MenuCommand::DeleteCommand.id()));
        assert!(ids(false).contains(&MenuCommand::SaveAsCommand.id()));
        assert!(!ids(false).contains(&MenuCommand::DeleteCommand.id()));
    }
}
