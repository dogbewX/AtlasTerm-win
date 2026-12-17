//! Acceptance tests for `atlasterm_win::menus` (spec 09 §2.2, job 051 criterion 1).
//!
//! The native `HMENU` bar and popup menus are built from a pure-Rust model, so everything here is
//! headless: no window, `CreateMenu` or `TrackPopupMenuEx` call is made. Tests live in a `menu`
//! module so `cargo test --workspace menu` selects them.
//!
//! Contract assumed by these tests (`crates/atlasterm-win/src/menus.rs`):
//!
//! ```ignore
//! #[derive(Debug, Clone, Default)]
//! pub struct MenuBarState {
//!     pub foreground_process_count: usize,           // drives the Stop Process labels
//!     pub appearance: atlasterm_core::theme::AppearanceMode, // checked item in View ▸ Appearance
//! }
//! #[derive(Debug, Clone, PartialEq)]
//! pub enum MenuNode {
//!     Item(MenuItem),
//!     Separator,
//!     Submenu { label: String, children: Vec<MenuNode> },
//! }
//! #[derive(Debug, Clone, PartialEq)]
//! pub struct MenuItem {
//!     pub id: u16,                      // WM_COMMAND id, never 0
//!     pub label: String,                // display text (no accelerator; `&` mnemonics allowed)
//!     pub accelerator: Option<String>,  // e.g. "Ctrl+Shift+T"
//!     pub enabled: bool,
//!     pub checked: bool,
//! }
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
//! pub enum MenuCommand { NewSession, Exit, Settings, JumpToNextBlocked,
//!     Appearance(AppearanceMode), StopProcess(StopSignal), /* ...one per item... */ }
//! impl MenuCommand { pub fn from_id(id: u16) -> Option<Self>; pub fn id(self) -> u16; }
//! pub fn menu_bar(state: &MenuBarState) -> Vec<MenuNode>;      // top level = Submenu per menu
//! pub fn dispatch_menu_id(id: u16, handler: impl FnMut(MenuCommand)) -> bool;
//! pub enum ContextMenuKind { TerminalPane, Tab, SidebarSection, SidebarSession, CommandRow }
//! pub fn context_menu(kind: ContextMenuKind, state: &MenuBarState) -> Vec<MenuNode>;
//! ```

mod menu {
    use std::collections::HashSet;

    use atlasterm_core::agents::StopSignal;
    use atlasterm_core::theme::AppearanceMode;
    use atlasterm_win::menus::{
        context_menu, dispatch_menu_id, menu_bar, ContextMenuKind, MenuBarState, MenuCommand,
        MenuItem, MenuNode,
    };

    /// Strips `&` mnemonics and normalizes `...` to `…` so label checks are about wording only.
    fn norm(label: &str) -> String {
        label.replace('&', "").replace("...", "…").trim().to_string()
    }

    /// Display label and accelerator, tolerating an accelerator embedded after a tab.
    fn label_and_accel(item: &MenuItem) -> (String, Option<String>) {
        match (&item.accelerator, item.label.split_once('\t')) {
            (Some(a), _) => (norm(&item.label), Some(a.trim().to_string())),
            (None, Some((l, a))) => (norm(l), Some(a.trim().to_string())),
            (None, None) => (norm(&item.label), None),
        }
    }

    fn leaves<'a>(nodes: &'a [MenuNode], out: &mut Vec<&'a MenuItem>) {
        for node in nodes {
            match node {
                MenuNode::Item(item) => out.push(item),
                MenuNode::Separator => {}
                MenuNode::Submenu { children, .. } => leaves(children, out),
            }
        }
    }

    fn all_items(nodes: &[MenuNode]) -> Vec<&MenuItem> {
        let mut out = Vec::new();
        leaves(nodes, &mut out);
        out
    }

    fn top(bar: &[MenuNode], name: &str) -> Vec<MenuNode> {
        bar.iter()
            .find_map(|n| match n {
                MenuNode::Submenu { label, children } if norm(label) == name => {
                    Some(children.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("menu bar has no top-level `{name}` menu"))
    }

    fn submenu(nodes: &[MenuNode], name: &str) -> Vec<MenuNode> {
        nodes
            .iter()
            .find_map(|n| match n {
                MenuNode::Submenu { label, children } if norm(label).starts_with(name) => {
                    Some(children.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no `{name}` submenu"))
    }

    fn find<'a>(items: &[&'a MenuItem], prefix: &str) -> &'a MenuItem {
        items
            .iter()
            .copied()
            .find(|i| label_and_accel(i).0.starts_with(prefix))
            .unwrap_or_else(|| panic!("no menu item starting with `{prefix}`"))
    }

    fn dispatched(id: u16) -> Vec<MenuCommand> {
        let mut seen = Vec::new();
        dispatch_menu_id(id, &mut |cmd: MenuCommand| seen.push(cmd));
        seen
    }

    fn state(count: usize) -> MenuBarState {
        MenuBarState {
            foreground_process_count: count,
            ..MenuBarState::default()
        }
    }

    /// (label, accelerator) of one expected menu item.
    type Expected = (&'static str, Option<&'static str>);

    /// Expected leaf items per top-level menu: (label, accelerator) in display order.
    fn expected() -> Vec<(&'static str, Vec<Expected>)> {
        vec![
            (
                "File",
                vec![
                    ("New Session", Some("Ctrl+Shift+T")),
                    ("New Agent…", Some("Ctrl+Alt+N")),
                    ("New Worktree…", Some("Ctrl+Alt+G")),
                    ("New Section…", Some("Ctrl+Shift+N")),
                    ("Open Folder…", Some("Ctrl+Shift+O")),
                    ("Close Pane", Some("Ctrl+Shift+W")),
                    ("Close Tab", Some("Ctrl+Alt+W")),
                    ("Exit", None),
                ],
            ),
            (
                "Edit",
                vec![
                    ("Copy", Some("Ctrl+Shift+C")),
                    ("Paste", Some("Ctrl+Shift+V")),
                    ("Paste Selection", Some("Alt+Shift+V")),
                    ("Save Selection as Command…", Some("Ctrl+Shift+S")),
                    ("Select All", None),
                    ("Clear Scrollback", None),
                    ("Settings…", Some("Ctrl+,")),
                ],
            ),
            (
                "View",
                vec![
                    ("Toggle Sidebar", Some("Ctrl+Alt+S")),
                    ("Toggle Inspector", Some("Ctrl+Alt+I")),
                    ("Show Commands", Some("Ctrl+Alt+C")),
                    ("Sessions Window", Some("Ctrl+Alt+H")),
                    ("System", None),
                    ("Light", None),
                    ("Dark", None),
                ],
            ),
            (
                "Section",
                vec![
                    ("Next Section", Some("Ctrl+Alt+Down")),
                    ("Previous Section", Some("Ctrl+Alt+Up")),
                    ("Rename Section…", None),
                    ("Set Default Folder…", None),
                    ("Reveal in Explorer", None),
                    ("Remove Section…", None),
                ],
            ),
            (
                "Shell",
                vec![
                    ("2 Side by Side", Some("Ctrl+Alt+2")),
                    ("2 Stacked", Some("Ctrl+Alt+Shift+2")),
                    ("3 Columns", Some("Ctrl+Alt+3")),
                    ("4 Grid", Some("Ctrl+Alt+4")),
                    ("Expand Session", Some("Ctrl+Shift+Enter")),
                    ("Jump to Next Blocked Agent", Some("Ctrl+Alt+B")),
                    ("Interrupt", Some("Ctrl+Shift+.")),
                    ("Terminate", None),
                    ("Force Kill", None),
                ],
            ),
            (
                "Help",
                vec![("Check for Updates…", None), ("About AtlasTerm", None)],
            ),
        ]
    }

    #[test]
    fn menu_bar_has_top_level_menus_in_order() {
        let bar = menu_bar(&MenuBarState::default());
        let names: Vec<String> = bar
            .iter()
            .map(|n| match n {
                MenuNode::Submenu { label, .. } => norm(label),
                other => panic!("top-level menu bar entry must be a submenu, got {other:?}"),
            })
            .collect();
        assert_eq!(names, ["File", "Edit", "View", "Section", "Shell", "Help"]);
    }

    #[test]
    fn menu_bar_items_and_accelerators_match_spec() {
        let bar = menu_bar(&state(2));
        for (menu_name, want) in expected() {
            let children = top(&bar, menu_name);
            let items = all_items(&children);
            let got: Vec<String> = items.iter().map(|i| label_and_accel(i).0).collect();
            assert_eq!(
                items.len(),
                want.len(),
                "`{menu_name}` should have exactly {} commands, got {got:?}",
                want.len()
            );
            for (label, accel) in want {
                let item = find(&items, label);
                let (_, got_accel) = label_and_accel(item);
                if let Some(accel) = accel {
                    assert_eq!(
                        got_accel.as_deref(),
                        Some(accel),
                        "`{menu_name} ▸ {label}` accelerator"
                    );
                }
            }
        }
    }

    #[test]
    fn menu_bar_submenus_group_appearance_layout_and_stop_process() {
        let bar = menu_bar(&state(1));
        let view = top(&bar, "View");
        let appearance: Vec<String> = all_items(&submenu(&view, "Appearance"))
            .iter()
            .map(|i| label_and_accel(i).0)
            .collect();
        assert_eq!(appearance, ["System", "Light", "Dark"]);

        let shell = top(&bar, "Shell");
        let layout_menu = submenu(&shell, "Layout");
        let layout = all_items(&layout_menu);
        assert_eq!(layout.len(), 5, "Layout ▸ has 2 / 2 stacked / 3 / 4 / Expand");
        let stop_menu = submenu(&shell, "Stop Process");
        let stop = all_items(&stop_menu);
        assert_eq!(stop.len(), 3, "Stop Process ▸ has Interrupt / Terminate / Force Kill");
        assert!(label_and_accel(stop[0]).0.starts_with("Interrupt"));
        assert!(label_and_accel(stop[1]).0.starts_with("Terminate"));
        assert!(label_and_accel(stop[2]).0.starts_with("Force Kill"));
    }

    #[test]
    fn menu_bar_every_item_has_unique_nonzero_id_that_round_trips() {
        let bar = menu_bar(&state(4));
        let items = all_items(&bar);
        let mut ids = HashSet::new();
        let mut commands = HashSet::new();
        for item in &items {
            assert_ne!(item.id, 0, "`{}` uses reserved id 0", item.label);
            assert!(ids.insert(item.id), "duplicate menu id {} (`{}`)", item.id, item.label);
            let cmd = MenuCommand::from_id(item.id)
                .unwrap_or_else(|| panic!("`{}` id {} maps to no MenuCommand", item.label, item.id));
            assert_eq!(cmd.id(), item.id, "`{}` id does not round-trip", item.label);
            assert!(commands.insert(cmd), "`{}` duplicates command {cmd:?}", item.label);
        }
        assert_eq!(items.len(), 39, "spec 09 §2.2 lists 39 menu bar commands");
    }

    #[test]
    fn menu_dispatch_delivers_exactly_one_command_for_every_menu_bar_item() {
        let bar = menu_bar(&state(3));
        for item in all_items(&bar) {
            let seen = dispatched(item.id);
            assert_eq!(
                seen,
                vec![MenuCommand::from_id(item.id).unwrap()],
                "dispatch of `{}`",
                item.label
            );
            assert!(dispatch_menu_id(item.id, |_| {}), "`{}` must report handled", item.label);
        }
    }

    #[test]
    fn menu_dispatch_ignores_unknown_ids() {
        assert!(MenuCommand::from_id(0).is_none());
        assert!(dispatched(0).is_empty());
        assert!(!dispatch_menu_id(0, |_| {}));
        assert!(!dispatch_menu_id(u16::MAX, |_| {}));
        assert!(dispatched(u16::MAX).is_empty());
    }

    #[test]
    fn menu_dispatch_maps_named_items_to_expected_commands() {
        let bar = menu_bar(&state(2));
        let items = all_items(&bar);
        let cases: Vec<(&str, MenuCommand)> = vec![
            ("New Session", MenuCommand::NewSession),
            ("Exit", MenuCommand::Exit),
            ("Settings…", MenuCommand::Settings),
            ("Jump to Next Blocked Agent", MenuCommand::JumpToNextBlocked),
            ("System", MenuCommand::Appearance(AppearanceMode::System)),
            ("Light", MenuCommand::Appearance(AppearanceMode::Light)),
            ("Dark", MenuCommand::Appearance(AppearanceMode::Dark)),
            ("Interrupt", MenuCommand::StopProcess(StopSignal::Interrupt)),
            ("Terminate", MenuCommand::StopProcess(StopSignal::Terminate)),
            ("Force Kill", MenuCommand::StopProcess(StopSignal::Kill)),
        ];
        for (label, cmd) in cases {
            let item = find(&items, label);
            assert_eq!(dispatched(item.id), vec![cmd], "`{label}`");
            assert_eq!(cmd.id(), item.id, "`{label}` id");
        }
    }

    #[test]
    fn menu_stop_process_labels_carry_foreground_process_count() {
        for count in [2usize, 3, 7, 12] {
            let bar = menu_bar(&state(count));
            let shell = top(&bar, "Shell");
            let stop_menu = submenu(&shell, "Stop Process");
        let stop = all_items(&stop_menu);
            for (item, base) in stop.iter().zip(["Interrupt", "Terminate", "Force Kill"]) {
                let (label, _) = label_and_accel(item);
                assert!(label.starts_with(base), "`{label}` should start with `{base}`");
                assert!(
                    label.contains(&count.to_string()),
                    "`{label}` should show the {count} foreground processes"
                );
            }
        }
    }

    #[test]
    fn menu_stop_process_labels_change_with_count_but_ids_do_not() {
        let a = all_items(&submenu(&top(&menu_bar(&state(2)), "Shell"), "Stop Process"))
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let b = all_items(&submenu(&top(&menu_bar(&state(5)), "Shell"), "Stop Process"))
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.id, y.id, "Stop Process ids must be stable across counts");
            assert_ne!(x.label, y.label, "Stop Process labels must reflect the process count");
        }
    }

    #[test]
    fn menu_stop_process_without_foreground_process_is_disabled_and_unnumbered() {
        let bar = menu_bar(&state(0));
        let stop = all_items(&submenu(&top(&bar, "Shell"), "Stop Process"))
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for (item, base) in stop.iter().zip(["Interrupt", "Terminate", "Force Kill"]) {
            let (label, _) = label_and_accel(item);
            assert!(label.starts_with(base), "`{label}`");
            assert!(!item.enabled, "`{label}` must be disabled with no foreground process");
            assert!(!label.contains('0'), "`{label}` must not show a zero count");
        }
    }

    #[test]
    fn menu_appearance_checks_current_mode() {
        for mode in [AppearanceMode::System, AppearanceMode::Light, AppearanceMode::Dark] {
            let bar = menu_bar(&MenuBarState {
                appearance: mode,
                ..MenuBarState::default()
            });
            let items = all_items(&submenu(&top(&bar, "View"), "Appearance"))
                .into_iter()
                .cloned()
                .collect::<Vec<_>>();
            for item in &items {
                let is_current = MenuCommand::from_id(item.id) == Some(MenuCommand::Appearance(mode));
                assert_eq!(item.checked, is_current, "`{}` checked for {mode:?}", item.label);
            }
        }
    }

    #[test]
    fn menu_context_menus_exist_and_dispatch_for_every_target() {
        let kinds = [
            ContextMenuKind::TerminalPane,
            ContextMenuKind::Tab,
            ContextMenuKind::SidebarSection,
            ContextMenuKind::SidebarSession,
            ContextMenuKind::CommandRow,
        ];
        for kind in kinds {
            let nodes = context_menu(kind, &state(2));
            let items = all_items(&nodes);
            assert!(!items.is_empty(), "{kind:?} context menu is empty");
            let mut ids = HashSet::new();
            for item in items {
                assert_ne!(item.id, 0);
                assert!(ids.insert(item.id), "{kind:?}: duplicate id {}", item.id);
                let cmd = MenuCommand::from_id(item.id)
                    .unwrap_or_else(|| panic!("{kind:?} `{}` maps to no command", item.label));
                assert_eq!(dispatched(item.id), vec![cmd], "{kind:?} `{}`", item.label);
            }
        }
    }

    #[test]
    fn menu_terminal_pane_context_menu_offers_stop_process_with_count() {
        let nodes = context_menu(ContextMenuKind::TerminalPane, &state(3));
        let items = all_items(&nodes);
        let interrupt = find(&items, "Interrupt");
        assert_eq!(
            MenuCommand::from_id(interrupt.id),
            Some(MenuCommand::StopProcess(StopSignal::Interrupt))
        );
        assert!(label_and_accel(interrupt).0.contains('3'));
        let kill = find(&items, "Force Kill");
        assert_eq!(
            MenuCommand::from_id(kill.id),
            Some(MenuCommand::StopProcess(StopSignal::Kill))
        );
    }
}
