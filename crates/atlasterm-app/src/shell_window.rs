//! Native Win32 + Direct2D main window shell (spec 09 §3).
//!
//! One `D2DWindow` hosts the 3-column shell: 44pt toolbar, resizable sidebar (sections tree
//! with 3-second press-and-hold rename and the `Recent` panel), the 28pt update banner, tab bar,
//! recursive split tree / layout-first grids with live ConPTY panes, the resizable inspector
//! (`Info` / `Commands`), the status bar and the bottom-right toast stack. The `HMENU` menu bar
//! and the `Shell_NotifyIconW` tray icon are attached to the same window.
//!
//! Geometry and view-model state are pure Rust (`shell_layout`, `shell_model`, `keymap`); this
//! module only turns window events into in-process service calls and paints. Background
//! services reach the window through [`NativeUiSink`] (`PostMessageW(hwnd, WM_ATLAS_WAKE, ..)`).

#[cfg(windows)]
pub use imp::{snapshot_to_frame, run};

/// Non-Windows builds have no native shell.
#[cfg(not(windows))]
pub fn run(_state: crate::AppState) -> i32 {
    eprintln!("AtlasTerm requires Windows");
    1
}

/// Pure helpers shared by the shell (no HWND), unit-tested below.
pub mod logic {
    use atlasterm_core::agents::AgentState;
    use atlasterm_core::config::AppConfig;
    use atlasterm_core::session::{Session, Workspace};
    use atlasterm_win::tray::{close_action, CloseAction};

    /// What `WM_CLOSE` on the main window does.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum CloseDecision {
        /// Let the window close; the message loop ends and `graceful_shutdown` runs.
        Close,
        /// Hide the window and keep panes running in the tray.
        HideToTray,
    }

    /// `quitting` (tray *Quit AtlasTerm*, File > Exit) always closes; otherwise
    /// `keep_running_in_tray` decides via [`close_action`].
    pub fn close_decision(quitting: bool, config: &AppConfig) -> CloseDecision {
        if quitting {
            return CloseDecision::Close;
        }
        match close_action(config) {
            CloseAction::HideToTray => CloseDecision::HideToTray,
            CloseAction::Shutdown => CloseDecision::Close,
        }
    }

    /// Rolled-up attention state of a set of agent states: Blocked > Working > Done > Idle.
    pub fn rollup<I: IntoIterator<Item = AgentState>>(states: I) -> Option<AgentState> {
        let rank = |s: AgentState| match s {
            AgentState::Blocked => 4,
            AgentState::Working => 3,
            AgentState::Done => 2,
            AgentState::Idle => 1,
            AgentState::Unknown => 0,
        };
        states
            .into_iter()
            .filter(|s| *s != AgentState::Unknown)
            .max_by_key(|s| rank(*s))
    }

    /// Agent states of every pane in a section.
    pub fn section_states(ws: &Workspace) -> Vec<AgentState> {
        ws.tabs
            .iter()
            .flat_map(|t| t.layout.panes())
            .filter_map(|p| p.agent.as_ref().map(|a| a.state))
            .collect()
    }

    /// Blocked agents in a section (the sidebar `● N` pill).
    pub fn section_blocked(ws: &Workspace) -> usize {
        section_states(ws)
            .into_iter()
            .filter(|s| *s == AgentState::Blocked)
            .count()
    }

    /// Blocked agents across the whole session (toolbar capsule).
    pub fn session_blocked(session: &Session) -> usize {
        session.workspaces.iter().map(section_blocked).sum()
    }

    /// The focused section, falling back to the first one.
    pub fn focused_section(session: &Session) -> Option<&Workspace> {
        session
            .focused_workspace_id
            .as_deref()
            .and_then(|id| session.workspaces.iter().find(|w| w.id == id))
            .or_else(|| session.workspaces.first())
    }

    /// Terminal grid size for a pane body of `width` x `height` DIPs.
    pub fn grid_size(width: f32, height: f32, cell_w: f32, cell_h: f32) -> (u16, u16) {
        if cell_w <= 0.0 || cell_h <= 0.0 {
            return (80, 24);
        }
        let cols = ((width - 8.0).max(0.0) / cell_w).floor() as u16;
        let rows = ((height - 4.0).max(0.0) / cell_h).floor() as u16;
        (cols.max(2), rows.max(1))
    }

    /// Text of the 10 s Stop Process countdown in the status bar.
    pub fn stop_countdown_label(leader: &str, remaining_ms: u64) -> String {
        let secs = remaining_ms.div_ceil(1000);
        format!("Stopping {leader} \u{00B7} {secs}s")
    }

    /// Force Kill asks for inline confirmation when more than 3 processes would be killed.
    pub fn force_kill_needs_confirmation(process_count: usize) -> bool {
        process_count > 3
    }
}

#[cfg(windows)]
mod imp {
    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, HashSet};
    use std::rc::Rc;
    use std::sync::{Arc, OnceLock};
    use std::time::Instant;

    use atlasterm_core::agents::{AgentState, StopSignal};
    use atlasterm_core::git::GitStatus;
    use atlasterm_core::notify::build_tray_menu;
    use atlasterm_core::registry::{
        RankedCommand, SavedCommand, SavedCommandScope, SessionRecord,
    };
    use atlasterm_core::session::{Axis, GridOrientation, SidebarEntry};
    use atlasterm_core::terminal::{CellAttrs, PaneSize, TerminalSurfaceSnapshot};
    use atlasterm_core::theme::{AppearanceMode, Rgb, TerminalTheme};
    use atlasterm_core::ui_kit::{
        Clipboard, CursorShape, KeyModifiers as TextMods, MouseButton, Point, Rect,
        TextInputOutcome, TextInputState, TextKey, UiPalette,
    };
    use atlasterm_win::d2d_painter::{D2DPainter, IconKind, TextAlign, UiFont, UiFontSize};
    use atlasterm_win::d2d_window::{
        run_message_loop, D2DWindow, Modifiers, WindowConfig, WindowContext, WindowEvent,
        WindowHandler, WindowWaker,
    };
    use atlasterm_win::menus::{
        context_menu, dispatch_menu_id, set_menu_bar, track_context_menu, ContextMenuKind,
        MenuBarState, MenuCommand,
    };
    use atlasterm_win::ime::ImeCaret;
    use atlasterm_win::terminal_painter::{paint_terminal, ScrollbackInfo, TermCell, TermFrame};
    use atlasterm_win::tray::{
        decode_tray_callback, hide_window, restore_window, tray_command_close_action,
        window_shown, CloseAction, TrayIcon, TrayMouse, WM_ATLAS_TRAY,
    };
    use serde_json::{json, Value};
    use tracing::warn;

    use super::logic;
    use crate::api_host::{
        start_pipe_server_with_sink, NativeUiSink, UiEvent, UiEventSink, WakePoster,
    };
    use atlasterm_core::agents::resume::{format_command, ShellQuotingStyle};
    use atlasterm_core::config::AppClipboardWrite;
    use atlasterm_core::integrations::IntegrationStatus;
    use atlasterm_core::modals::about::AboutModal;
    use atlasterm_core::modals::default_folder::DefaultFolderModal;
    use atlasterm_core::modals::integration_offer::{IntegrationOfferModal, IntegrationOfferOutcome};
    use atlasterm_core::modals::license_gate::{LicenseGate, LicenseGateOutcome};
    use atlasterm_core::modals::new_agent::{AgentChoice, NewAgentModal, NewAgentRequest, Placement};
    use atlasterm_core::modals::section::{
        NewSectionModal, RemoveSectionError, RemoveSectionModal, SavedCommandPolicy, SectionChoice,
    };
    use atlasterm_core::modals::terminal_prompts::{
        needs_multiline_confirmation, MultilinePasteOutcome, MultilinePastePrompt, Osc52Prompt,
        TerminalPrompt,
    };
    use atlasterm_core::modals::update_prompt::{UpdateOutcome, UpdatePrompt};
    use atlasterm_core::modals::worktree::{NewWorktreeModal, NewWorktreeRequest, RemoveWorktreeModal};
    use atlasterm_core::modals::{FirstRunSequence, FirstRunStep, LocalClock};
    use atlasterm_core::settings_view::SettingsTab;

    use crate::keymap::{encode_for_pane, route_key, AuxWindow, KeyRoute, ShellCommand};
    use crate::modal_layer::{FolderPurpose, Modal, ModalEffect, ModalLayer, PromptResult};
    use crate::sessions_window::{self, SessionsWindowHost};
    use crate::settings_window::{self, SettingsWindowHost};
    use crate::notifications::ShellBinding;
    use crate::pane_host::PaneSpawnRequest;
    use crate::registry_commands::{self, PaneCommandsPayload, PickSlotTarget, SessionsWindowParams};
    use crate::session_manager::SessionStatePayload;
    use crate::settings_commands;
    use crate::shell_layout::{
        layout_split_tree, pane_header_split, ratio_for_drag, toast_rects, DividerRect, GridPreset,
        ShellHit, ShellLayout, ToolbarButton, GRID_GAP,
    };
    use crate::shell_model::{slot_header_label, InspectorTab, ShellEffect, ShellModel};
    use crate::tray::{self, TrayOutcome};
    use crate::AppState;

    const TIMER_HOLD: usize = 1;
    const TIMER_TOASTS: usize = 2;
    const TIMER_TICK: usize = 3;

    const ROW_H: f32 = 24.0;
    const TAB_W: f32 = 160.0;
    const INSPECTOR_ROW_H: f32 = 22.0;
    const STOP_COUNTDOWN_MS: u64 = 10_000;
    const UNDO_WINDOW_MS: u64 = 10_000;
    const NOTICE_MS: u64 = 4_000;

    /// Poster that becomes live once the window exists (services start before the HWND).
    #[derive(Default)]
    struct DeferredWaker(OnceLock<WindowWaker>);

    impl WakePoster for DeferredWaker {
        fn post_wake(&self) -> bool {
            self.0.get().is_some_and(|w| w.wake())
        }
    }

    /// Converts a VT surface snapshot to the painter's frame.
    pub fn snapshot_to_frame(
        snap: &TerminalSurfaceSnapshot,
        theme: &TerminalTheme,
        focused: bool,
    ) -> TermFrame {
        let cols = usize::from(snap.cols);
        let rows: Vec<Vec<TermCell>> = snap
            .cells
            .chunks(cols.max(1))
            .map(|row| {
                row.iter()
                    .map(|c| {
                        let (fg, bg) = if c.attrs.contains(CellAttrs::INVERSE) {
                            (c.bg, c.fg)
                        } else {
                            (c.fg, c.bg)
                        };
                        TermCell {
                            ch: c.text.chars().next().unwrap_or(' '),
                            fg,
                            bg,
                            bold: c.attrs.contains(CellAttrs::BOLD),
                            italic: c.attrs.contains(CellAttrs::ITALIC),
                            underline: c.attrs.contains(CellAttrs::UNDERLINE),
                            wide: c.attrs.contains(CellAttrs::WIDE),
                            wide_spacer: c.attrs.contains(CellAttrs::WIDE_CONTINUATION),
                        }
                    })
                    .collect()
            })
            .collect();
        TermFrame {
            rows,
            default_bg: theme.background,
            cursor: (snap.cursor.visible && snap.scrollback_offset == 0)
                .then_some((usize::from(snap.cursor.row), usize::from(snap.cursor.col))),
            cursor_color: theme.cursor,
            focused,
            selection: Vec::new(),
            selection_color: theme.selection,
            url_hover: None,
            scrollback: (snap.scrollback_offset > 0).then_some(ScrollbackInfo {
                offset: snap.scrollback_offset,
                history: snap.scrollback_offset.max(1),
            }),
            scrollbar_color: theme.foreground,
        }
    }

    /// Clickable thing registered while painting.
    #[derive(Debug, Clone, PartialEq)]
    enum Target {
        Section(String),
        RepoGroup(String),
        SessionRow { section: String, tab: String },
        MissingFolder,
        Recent(String),
        RecentShowAll,
        Tab(String),
        TabClose(String),
        TabAdd,
        Pane(String),
        MoveToTab { tab: String, slot: usize },
        SlotOpen { tab: String, slot: usize },
        SlotNew { tab: String, slot: usize },
        SlotPast { section: String, tab: String, slot: usize },
        Divider(DividerRect),
        InspectorTab(InspectorTab),
        InspectorSection(&'static str),
        Action(&'static str),
        SavedAdd,
        SavedRow(usize),
        SavedRemove(usize),
        RecentCmd(usize),
        RecentCmdBookmark(usize),
        HistoryRow(usize),
        HistoryStar(usize),
        Toast(u64),
        ForceKill(bool),
    }

    #[derive(Debug, Clone)]
    enum Drag {
        Sidebar,
        Inspector,
        Recent { start_y: f32, start_h: f32 },
        Divider(DividerRect),
        Tab { tab: String },
    }

    #[derive(Debug, Clone)]
    enum EditKind {
        Section(String),
        Tab(String),
    }

    struct Editing {
        kind: EditKind,
        input: TextInputState,
    }

    struct StopCountdown {
        pane_id: String,
        leader: String,
        deadline_ms: u64,
    }

    #[derive(Default)]
    struct InspectorData {
        pane_id: Option<String>,
        commands: Option<PaneCommandsPayload>,
        saved: Vec<SavedCommand>,
        ranked: Vec<RankedCommand>,
        history_expanded: Option<usize>,
        focused_saved: Option<usize>,
    }

    struct SystemClipboard;

    impl Clipboard for SystemClipboard {
        fn get_text(&mut self) -> Option<String> {
            atlasterm_win::clipboard::read_text().ok()
        }
        fn set_text(&mut self, text: &str) {
            let _ = atlasterm_win::clipboard::write_text(text);
        }
    }

    /// The main window's handler.
    struct ShellWindow {
        state: Arc<AppState>,
        sink: Arc<NativeUiSink>,
        ui: Arc<dyn UiEventSink>,
        rt: tokio::runtime::Handle,
        hwnd: Rc<Cell<isize>>,
        tray: Rc<RefCell<Option<TrayIcon>>>,
        model: ShellModel,
        width: f32,
        height: f32,
        dpi: u32,
        session: SessionStatePayload,
        hits: Vec<(Rect, Target)>,
        drag: Option<Drag>,
        pointer: Point,
        editing: Option<Editing>,
        collapsed_groups: HashSet<String>,
        collapsed_inspector: HashSet<&'static str>,
        recent: Vec<SessionRecord>,
        inspector: InspectorData,
        git: HashMap<String, Option<GitStatus>>,
        git_pending: HashSet<String>,
        pane_sizes: HashMap<String, (u16, u16)>,
        spawn_failed: HashSet<String>,
        pending_commands: HashMap<String, String>,
        notice: Option<(String, u64)>,
        undo: Option<(SavedCommand, u64)>,
        stop: Option<StopCountdown>,
        force_kill_confirm: Option<(String, usize)>,
        context: Option<Target>,
        palette: UiPalette,
        theme: TerminalTheme,
        quitting: bool,
        epoch: Instant,
        menu_state: MenuBarState,
        /// Scrim + card modal layer (first-run gates, dialogs, terminal safety prompts).
        modals: ModalLayer,
        first_run: FirstRunSequence,
        pending_offer: Vec<IntegrationStatus>,
        sessions_window: SessionsWindowHost,
        settings_window: SettingsWindowHost,
        /// Grid tab of the slot a New Agent… modal was opened from.
        slot_tab: Option<String>,
        /// Repository whose bootstrap plan the New Worktree modal shows.
        worktree_plan_repo: Option<String>,
        /// OSC 52 clipboard writes waiting for the Allow / Always / Never prompt, per pane.
        pending_clipboard: HashMap<String, String>,
        update_url: Option<String>,
        update_prompted: bool,
        /// Terminal font size the painter was last built with.
        terminal_font: u16,
        /// Focused pane's text cursor from the last paint (IME popup anchor).
        ime_caret: Option<ImeCaret>,
    }

    /// Starts AtlasTerm's native shell and blocks in the message loop. Returns the exit code.
    pub fn run(state: AppState) -> i32 {
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                warn!(error = %err, "failed to start the async runtime");
                return 1;
            }
        };
        // Debounced autosaves and pane pipelines find the runtime from the UI thread.
        let _guard = runtime.enter();
        atlasterm_win::toast::set_app_user_model_id(crate::APP_USER_MODEL_ID);

        let state = Arc::new(state);
        let waker = Arc::new(DeferredWaker::default());
        let sink = Arc::new(NativeUiSink::new(waker.clone()));
        let ui: Arc<dyn UiEventSink> = sink.clone();
        let hwnd_cell = Rc::new(Cell::new(0isize));
        let tray_cell: Rc<RefCell<Option<TrayIcon>>> = Rc::new(RefCell::new(None));

        let cfg = state.config.load();
        let handler = ShellWindow::new(
            Arc::clone(&state),
            Arc::clone(&sink),
            Arc::clone(&ui),
            runtime.handle().clone(),
            Rc::clone(&hwnd_cell),
            Rc::clone(&tray_cell),
            cfg.appearance,
        );
        let window = match D2DWindow::create(
            WindowConfig {
                title: "AtlasTerm".to_string(),
                width: 1400.0,
                height: 900.0,
                accept_files: true,
                quit_on_destroy: true,
                ..WindowConfig::default()
            },
            Box::new(handler),
        ) {
            Ok(w) => w,
            Err(err) => {
                warn!(error = %err, "failed to create the main window");
                return 1;
            }
        };
        let hwnd = window.hwnd();
        hwnd_cell.set(hwnd);
        let _ = waker.0.set(window.waker());
        // Restore the last bounds (clamped to the monitors attached now) before showing.
        let maximized = cfg
            .window_placement
            .map(|saved| atlasterm_win::window_placement::restore(hwnd, &saved).maximized)
            .unwrap_or(false);

        if let Err(err) = set_menu_bar(
            hwnd,
            &MenuBarState {
                appearance: cfg.appearance,
                ..MenuBarState::default()
            },
        ) {
            warn!(error = %err, "failed to build the menu bar");
        }
        let session = state.sessions.snapshot().session;
        let summary = atlasterm_core::notify::summarize(&session);
        match TrayIcon::add(
            hwnd,
            tray::TRAY_ID,
            None,
            &atlasterm_core::notify::tooltip(&summary),
        ) {
            Ok(icon) => *tray_cell.borrow_mut() = Some(icon),
            Err(err) => warn!(error = %err, "failed to create tray icon"),
        }

        state.notifications.start(ShellBinding {
            hwnd,
            ui: Arc::clone(&ui),
            sessions: Arc::clone(&state.sessions),
        });
        state.monitor.start(Arc::clone(&ui));
        start_pipe_server_with_sink(&state, Arc::clone(&ui));
        crate::integration_commands::spawn_startup_refresh();
        state.updates.start(Arc::clone(&ui));

        if maximized {
            window.show_maximized();
        } else {
            window.show();
        }
        window.invalidate();
        let code = run_message_loop();

        crate::graceful_shutdown(&state);
        tray_cell.borrow_mut().take();
        drop(window);
        code
    }

    fn mods_to_text(m: Modifiers) -> TextMods {
        TextMods {
            ctrl: m.ctrl,
            shift: m.shift,
            alt: m.alt,
        }
    }

    fn mods_to_term(m: Modifiers) -> atlasterm_core::terminal::KeyModifiers {
        atlasterm_core::terminal::KeyModifiers::new(m.shift, m.ctrl, m.alt)
    }

    fn text_key(vk: u16) -> Option<TextKey> {
        Some(match vk {
            0x25 => TextKey::Left,
            0x27 => TextKey::Right,
            0x26 => TextKey::Up,
            0x28 => TextKey::Down,
            0x24 => TextKey::Home,
            0x23 => TextKey::End,
            0x08 => TextKey::Backspace,
            0x2E => TextKey::Delete,
            0x0D => TextKey::Enter,
            0x1B => TextKey::Escape,
            0x09 => TextKey::Tab,
            _ => return None,
        })
    }

    fn appearance_str(mode: AppearanceMode) -> &'static str {
        match mode {
            AppearanceMode::System => "system",
            AppearanceMode::Light => "light",
            AppearanceMode::Dark => "dark",
        }
    }

    fn themes_for(mode: AppearanceMode) -> (UiPalette, TerminalTheme) {
        let dark = match mode {
            AppearanceMode::Dark => true,
            AppearanceMode::Light => false,
            AppearanceMode::System => atlasterm_win::d2d_window::system_prefers_dark(),
        };
        if dark {
            (UiPalette::atlas_dark(), TerminalTheme::atlas_dark())
        } else {
            (UiPalette::atlas_light(), TerminalTheme::atlas_light())
        }
    }

    fn short(text: &str, max: usize) -> String {
        if text.chars().count() <= max {
            text.to_string()
        } else {
            let mut s: String = text.chars().take(max.saturating_sub(1)).collect();
            s.push('\u{2026}');
            s
        }
    }

    impl ShellWindow {
        #[allow(clippy::too_many_arguments)]
        fn new(
            state: Arc<AppState>,
            sink: Arc<NativeUiSink>,
            ui: Arc<dyn UiEventSink>,
            rt: tokio::runtime::Handle,
            hwnd: Rc<Cell<isize>>,
            tray: Rc<RefCell<Option<TrayIcon>>>,
            appearance: AppearanceMode,
        ) -> Self {
            let session = state.sessions.snapshot();
            let mut model = ShellModel::new();
            model.sidebar_visible = session.session.sidebar_visible;
            model.inspector_visible = session.session.inspector_visible;
            model.blocked_count = logic::session_blocked(&session.session);
            if let Some(notice) = state.updates.current_notice() {
                model.set_update_available(Some(notice.info.version));
            }
            let (palette, theme) = themes_for(appearance);
            let mut shell = Self {
                state,
                sink,
                ui,
                rt,
                hwnd,
                tray,
                model,
                width: 1400.0,
                height: 900.0,
                dpi: 96,
                session,
                hits: Vec::new(),
                drag: None,
                pointer: Point::new(0.0, 0.0),
                editing: None,
                collapsed_groups: HashSet::new(),
                collapsed_inspector: HashSet::new(),
                recent: Vec::new(),
                inspector: InspectorData::default(),
                git: HashMap::new(),
                git_pending: HashSet::new(),
                pane_sizes: HashMap::new(),
                spawn_failed: HashSet::new(),
                pending_commands: HashMap::new(),
                notice: None,
                undo: None,
                stop: None,
                force_kill_confirm: None,
                context: None,
                palette,
                theme,
                quitting: false,
                epoch: Instant::now(),
                menu_state: MenuBarState {
                    appearance,
                    ..MenuBarState::default()
                },
                modals: ModalLayer::new(),
                first_run: FirstRunSequence::new(true, false, false),
                pending_offer: Vec::new(),
                sessions_window: SessionsWindowHost::new(),
                settings_window: SettingsWindowHost::new(),
                slot_tab: None,
                worktree_plan_repo: None,
                pending_clipboard: HashMap::new(),
                update_url: None,
                update_prompted: false,
                terminal_font: 0,
                ime_caret: None,
            };
            shell.refresh_registry();
            shell.start_first_run();
            shell
        }

        fn now_ms(&self) -> u64 {
            self.epoch.elapsed().as_millis() as u64
        }

        fn hwnd(&self) -> isize {
            self.hwnd.get()
        }

        /// Persists the main window's bounds and maximized state when they changed.
        fn save_placement(&self) {
            let Some(placement) = atlasterm_win::window_placement::capture(self.hwnd()) else {
                return;
            };
            if self.state.config.load().window_placement != Some(placement) {
                if let Err(err) = self
                    .state
                    .config
                    .update(|c| c.window_placement = Some(placement))
                {
                    warn!(error = %err, "failed to save the window placement");
                }
            }
        }

        fn layout(&self) -> ShellLayout {
            ShellLayout::compute(&self.model.layout_input(self.width, self.height))
        }

        fn set_notice(&mut self, text: impl Into<String>) {
            self.notice = Some((text.into(), self.now_ms() + NOTICE_MS));
        }

        // ------------------------------------------------------------------ first run & modals

        /// LicenseGate → Default Folder → Integration Offer; each gate waits for the previous.
        fn start_first_run(&mut self) {
            let launch = settings_commands::launch_state(&self.state);
            self.pending_offer = crate::integration_commands::pending_offer_now();
            self.first_run = FirstRunSequence::new(
                launch.eula_accepted,
                launch.needs_folder_prompt,
                !self.pending_offer.is_empty(),
            );
            self.show_first_run_step();
        }

        fn show_first_run_step(&mut self) {
            match self.first_run.current() {
                Some(FirstRunStep::LicenseGate) => {
                    self.modals.open(Modal::LicenseGate(LicenseGate::new(300.0)))
                }
                Some(FirstRunStep::DefaultFolder) => {
                    let launch = settings_commands::launch_state(&self.state);
                    if launch.needs_folder_prompt {
                        self.modals
                            .open(Modal::DefaultFolder(DefaultFolderModal::new(launch.home)));
                    } else {
                        self.first_run.complete(FirstRunStep::DefaultFolder);
                        self.show_first_run_step();
                    }
                }
                Some(FirstRunStep::IntegrationOffer) => {
                    let pending = std::mem::take(&mut self.pending_offer);
                    self.modals
                        .open(Modal::IntegrationOffer(IntegrationOfferModal::new(pending)));
                }
                None => {}
            }
        }

        fn quoting_style(&self) -> ShellQuotingStyle {
            let kind = self
                .state
                .sessions
                .available_shells()
                .into_iter()
                .find(|s| s.is_default)
                .map(|s| s.kind)
                .unwrap_or(atlasterm_core::terminal::ShellKind::WindowsPowerShell);
            ShellQuotingStyle::from(kind)
        }

        fn default_folder(&self) -> String {
            settings_commands::launch_state(&self.state).default_folder
        }

        /// New Section… (`Ctrl+Shift+N`); `folder` pre-fills it (Explorer drop, `Ctrl+Shift+O`).
        fn open_new_section(&mut self, folder: Option<String>) {
            let default = self.default_folder();
            let modal = match folder {
                Some(path) => NewSectionModal::from_folder_drop(&path, default),
                None => NewSectionModal::new(default),
            };
            self.modals.open(Modal::NewSection(modal));
        }

        fn open_remove_section(&mut self, section_id: &str) {
            let ws = &self.session.session.workspaces;
            let sections: Vec<SectionChoice> = ws
                .iter()
                .map(|w| SectionChoice {
                    id: w.id.clone(),
                    name: w.name.clone(),
                })
                .collect();
            let sessions = ws
                .iter()
                .find(|w| w.id == section_id)
                .map(|w| w.tabs.iter().map(|t| t.layout.panes().len()).sum())
                .unwrap_or(0);
            let saved =
                registry_commands::section_saved_command_count(&self.state, section_id.to_string());
            match RemoveSectionModal::new(section_id, sections, sessions, saved) {
                Ok(modal) => self.modals.open(Modal::RemoveSection(modal)),
                Err(RemoveSectionError::LastSection) => {
                    self.set_notice("The last section cannot be removed")
                }
                Err(RemoveSectionError::UnknownSection) => {}
            }
        }

        /// New Agent… (`Ctrl+Alt+N`); `slot` preselects an empty grid slot as the placement.
        fn open_new_agent(&mut self, slot: Option<(String, usize)>) {
            let cfg = self.state.config.load();
            let cwd = logic::focused_section(&self.session.session)
                .map(|w| w.root.clone())
                .filter(|r| !r.trim().is_empty())
                .unwrap_or_else(|| self.default_folder());
            let mut modal = NewAgentModal::new(
                self.state.monitor.bundled_manifests(),
                cwd,
                cfg.agent_launch_overrides.clone(),
                self.quoting_style(),
            );
            self.slot_tab = None;
            if let Some((tab, n)) = slot {
                modal = modal.with_slot(n);
                self.slot_tab = Some(tab);
            }
            self.modals.open(Modal::NewAgent(modal));
        }

        /// New Worktree… (`Ctrl+Alt+G`): section roots as the repo picker, focused one first.
        fn open_new_worktree(&mut self) {
            let mut repos: Vec<String> = Vec::new();
            if let Some(ws) = logic::focused_section(&self.session.session) {
                repos.push(ws.root.clone());
            }
            for w in &self.session.session.workspaces {
                if !repos.iter().any(|r| r.eq_ignore_ascii_case(&w.root)) {
                    repos.push(w.root.clone());
                }
            }
            repos.retain(|r| !r.trim().is_empty());
            let agents: Vec<String> = self
                .state
                .monitor
                .bundled_manifests()
                .into_iter()
                .map(|m| m.id)
                .collect();
            let model = NewWorktreeModal::new(repos, None, &LocalClock);
            self.worktree_plan_repo = None;
            self.modals.open(Modal::NewWorktree { model, agents });
            self.refresh_worktree_plan();
        }

        /// Supplies the `.atlasterm.yaml` plan for the New Worktree modal's selected repository.
        fn refresh_worktree_plan(&mut self) {
            let Some(Modal::NewWorktree { model, .. }) = self.modals.modal() else {
                return;
            };
            let Some(repo) = model.repo().map(str::to_string) else {
                return;
            };
            if self.worktree_plan_repo.as_deref() == Some(repo.as_str()) {
                return;
            }
            let branch = model.branch().to_string();
            self.worktree_plan_repo = Some(repo.clone());
            let plan = crate::worktree_commands::worktree_bootstrap_preview(
                Arc::clone(&self.ui),
                &self.state,
                repo,
                branch,
                None,
            )
            .ok()
            .filter(|p| p.config.is_some())
            .map(|p| p.plan);
            self.modals.set_bootstrap_plan(plan);
        }

        /// Remove Worktree…: dirty-file count warning plus *Force*.
        fn open_remove_worktree(&mut self, section_id: Option<String>) {
            let Some(ws) = section_id
                .or_else(|| self.focused_section_id())
                .and_then(|id| self.session.session.workspaces.iter().find(|w| w.id == id))
            else {
                return;
            };
            if !ws.is_worktree {
                self.set_notice("This section is not a git worktree");
                return;
            }
            let root = ws.root.clone();
            let dirty = crate::worktree_commands::worktree_status(
                Arc::clone(&self.ui),
                &self.state,
                root.clone(),
            )
            .ok()
            .flatten()
            .map(|s| s.dirty_count as usize)
            .unwrap_or(0);
            self.modals
                .open(Modal::RemoveWorktree(RemoveWorktreeModal::new(root, dirty)));
        }

        /// `Ctrl+Alt+H` / `Ctrl+,`: opens (or raises) the native Sessions / Settings window.
        fn open_aux_window(&mut self, which: AuxWindow) {
            match which {
                AuxWindow::Sessions => sessions_window::SessionsWindowHost::open(
                    &mut self.sessions_window,
                    &self.state,
                    &self.ui,
                    SessionsWindowParams::default(),
                ),
                AuxWindow::Settings => settings_window::SettingsWindowHost::open(
                    &mut self.settings_window,
                    &self.state,
                    &self.ui,
                    None,
                ),
            }
        }

        /// Closing the main window closes the Sessions and Settings windows too.
        fn close_aux_windows(&mut self) {
            self.sessions_window.close();
            self.settings_window.close();
        }

        /// Paste through the Multiline Paste prompt when the text has several lines.
        fn paste_text(&mut self, text: String) {
            let Some(pane) = self.focused_pane_id() else {
                return;
            };
            if needs_multiline_confirmation(&text, &self.state.config.load().mouse) {
                self.modals.push_prompt(
                    Some(&pane),
                    TerminalPrompt::MultilinePaste(MultilinePastePrompt::new(text)),
                );
            } else {
                self.write_pane(&pane, text.as_bytes());
            }
        }

        /// OSC 52 clipboard write from a pane, gated by `mouse.allow_app_clipboard_write`.
        fn request_clipboard_write(&mut self, pane: String, text: String) {
            match self.state.config.load().mouse.allow_app_clipboard_write {
                AppClipboardWrite::Always => {
                    let _ = atlasterm_win::clipboard::write_text(&text);
                }
                AppClipboardWrite::Never => {}
                AppClipboardWrite::Ask => {
                    let first = !self.pending_clipboard.contains_key(&pane);
                    self.pending_clipboard.insert(pane.clone(), text);
                    if first {
                        self.modals
                            .push_prompt(Some(&pane), TerminalPrompt::Osc52(Osc52Prompt::new()));
                    }
                }
            }
        }

        /// Runs what a modal asked for through the in-process services.
        fn run_modal_effect(&mut self, effect: ModalEffect) {
            let state = Arc::clone(&self.state);
            match effect {
                ModalEffect::Ignored | ModalEffect::Handled => {
                    if matches!(self.modals.modal(), Some(Modal::NewWorktree { .. })) {
                        self.refresh_worktree_plan();
                    }
                }
                ModalEffect::Closed => self.slot_tab = None,
                ModalEffect::EulaAccepted => {
                    // `eula_accepted_version = 1` through ConfigStore, then advance.
                    let _ = state.config.update(|c| LicenseGateOutcome::Accept.apply_to(c));
                    let _ = settings_commands::eula_accept(self.ui.as_ref(), &state);
                    self.first_run.complete(FirstRunStep::LicenseGate);
                    self.show_first_run_step();
                }
                ModalEffect::Quit => {
                    // Zero spawns: no pane is created before the gate is accepted.
                    self.quitting = true;
                    self.close_aux_windows();
                    atlasterm_win::shell_ui::post_quit(0);
                }
                ModalEffect::PickFolder(purpose) => {
                    let start = match purpose {
                        FolderPurpose::DefaultFolder => None,
                        FolderPurpose::NewSection => Some(self.default_folder()),
                    };
                    let picked = settings_commands::default_folder_pick(Some(self.hwnd()), start)
                        .ok()
                        .flatten();
                    let next = self.modals.folder_picked(picked);
                    self.run_modal_effect(next);
                }
                ModalEffect::DefaultFolderSet(path) => {
                    if let Err(err) =
                        settings_commands::default_folder_set(self.ui.as_ref(), &state, Some(path))
                    {
                        self.set_notice(err);
                    }
                    self.first_run.complete(FirstRunStep::DefaultFolder);
                    self.show_first_run_step();
                }
                ModalEffect::Integrations(outcome) => {
                    // Either choice persists `offered_integrations`, so the offer never repeats.
                    let _ = state.config.update(|c| outcome.apply_to(c));
                    let offered = outcome.offered().to_vec();
                    let kinds = match &outcome {
                        IntegrationOfferOutcome::Install { kinds, .. } => kinds.clone(),
                        _ => Vec::new(),
                    };
                    let ui = Arc::clone(&self.ui);
                    std::thread::spawn(move || {
                        if !kinds.is_empty() {
                            let results = crate::integration_commands::install_now(&kinds);
                            let failed: Vec<String> = results
                                .iter()
                                .filter(|r| !r.ok)
                                .map(|r| r.message.clone())
                                .collect();
                            let text = if failed.is_empty() {
                                format!("Installed hooks for {}", kinds.join(", "))
                            } else {
                                failed.join("; ")
                            };
                            ui.emit_event("shell-notice", json!(text));
                        }
                        if let Err(err) = crate::integration_commands::mark_offered_now(&offered) {
                            warn!(error = %err, "failed to record offered integrations");
                        }
                    });
                    self.first_run.complete(FirstRunStep::IntegrationOffer);
                    self.show_first_run_step();
                }
                ModalEffect::CreateSection { name, folder } => {
                    let p = crate::session_create_section(&state, name, Some(folder));
                    self.apply_payload(p);
                }
                ModalEffect::RemoveSection {
                    section_id,
                    move_sessions_to,
                    saved_commands,
                } => {
                    let p = crate::session_remove_section(
                        &state,
                        section_id,
                        move_sessions_to,
                        Some(saved_commands == SavedCommandPolicy::DeleteWithSection),
                    );
                    self.apply_payload(p);
                }
                ModalEffect::LaunchAgent(req) => self.launch_agent(req),
                ModalEffect::CreateWorktree(req) => self.create_worktree(req),
                ModalEffect::RemoveWorktree { path, force } => {
                    let ui = Arc::clone(&self.ui);
                    std::thread::spawn(move || {
                        if let Err(err) = crate::worktree_commands::worktree_remove(
                            Arc::clone(&ui),
                            &state,
                            Some(path),
                            None,
                            force,
                        ) {
                            ui.emit_event("shell-notice", json!(err));
                        }
                    });
                }
                ModalEffect::Prompt(result) => self.prompt_result(result),
            }
        }

        fn prompt_result(&mut self, result: PromptResult) {
            match result {
                PromptResult::Paste { pane, outcome } => {
                    let _ = self.state.config.update(|c| outcome.apply_to(c));
                    let text = match outcome {
                        MultilinePasteOutcome::Paste { text, .. }
                        | MultilinePasteOutcome::PasteAsOneLine { text, .. } => text,
                        _ => return,
                    };
                    if let Some(pane) = pane.or_else(|| self.focused_pane_id()) {
                        self.write_pane(&pane, text.as_bytes());
                    }
                }
                PromptResult::Osc52 { pane, outcome } => {
                    let _ = self.state.config.update(|c| outcome.apply_to(c));
                    let text = pane.and_then(|p| self.pending_clipboard.remove(&p));
                    if let (true, Some(text)) = (outcome.allows_write(), text) {
                        let _ = atlasterm_win::clipboard::write_text(&text);
                    }
                }
                PromptResult::Update(outcome) => {
                    let _ = self.state.config.update(|c| outcome.apply_to(c));
                    if outcome == UpdateOutcome::Download {
                        if let Some(url) = self.update_url.clone() {
                            let _ = atlasterm_win::shell_ui::open_url(&url);
                        }
                    }
                }
            }
        }

        fn launch_agent(&mut self, req: NewAgentRequest) {
            let state = Arc::clone(&self.state);
            let cwd = Some(req.cwd.clone()).filter(|c| !c.trim().is_empty());
            let label = req.label.clone();
            let (payload, pane) = match (req.placement, self.focused_pane_id()) {
                (Placement::SplitRight, Some(focused)) => {
                    let p = crate::session_split_pane(&state, focused, Axis::Horizontal, None, label);
                    let pane = p.created_id.clone();
                    (p, pane)
                }
                (Placement::Slot(n), _) => {
                    let Some(tab) = self.slot_tab.take().or_else(|| self.selected_tab_id()) else {
                        return;
                    };
                    let p = crate::session_create_pane_in_slot(&state, tab, n, cwd, None, label);
                    let pane = p.created_id.clone();
                    (p, pane)
                }
                _ => {
                    let p =
                        crate::session_add_tab(&state, self.focused_section_id(), cwd, None, label);
                    let pane = p.secondary_id.clone();
                    (p, pane)
                }
            };
            self.apply_payload(payload);
            let mut command = match req.agent {
                AgentChoice::PlainShell => String::new(),
                AgentChoice::Agent(_) => req.command.clone(),
            };
            if let (false, Some(prompt)) = (command.is_empty(), req.initial_prompt.as_ref()) {
                let quoted = format_command(std::slice::from_ref(prompt), self.quoting_style());
                command = format!("{command} {quoted}");
            }
            if let (Some(pane), false) = (pane, command.is_empty()) {
                self.send_resume_command(&pane, &command);
            }
        }

        fn create_worktree(&mut self, req: NewWorktreeRequest) {
            let state = Arc::clone(&self.state);
            let ui = Arc::clone(&self.ui);
            std::thread::spawn(move || {
                let request = crate::worktree_service::CreateWorktreeRequest {
                    repo: req.repo,
                    branch: req.branch,
                    base: req.base,
                    location: None,
                    bootstrap: Some(req.bootstrap),
                    agent: req.launch_agent,
                    shell_id: None,
                };
                if let Err(err) =
                    crate::worktree_commands::worktree_create(Arc::clone(&ui), &state, request)
                {
                    ui.emit_event("shell-notice", json!(err));
                }
            });
        }

        // ------------------------------------------------------------------ state sync

        fn apply_payload(&mut self, payload: SessionStatePayload) {
            self.session = payload;
            self.model.blocked_count = logic::session_blocked(&self.session.session);
            self.model.sidebar_visible = self.session.session.sidebar_visible;
            self.model.inspector_visible = self.session.session.inspector_visible;
            self.refresh_inspector(false);
        }

        fn refresh_registry(&mut self) {
            self.recent = registry_commands::registry_recent_sessions(
                &self.state,
                Some(crate::shell_model::RECENT_LIMIT),
            );
            self.refresh_inspector(true);
        }

        fn focused_pane_id(&self) -> Option<String> {
            let ws = logic::focused_section(&self.session.session)?;
            let tab = ws
                .selected_tab_id
                .as_deref()
                .and_then(|id| ws.tabs.iter().find(|t| t.id == id))
                .or_else(|| ws.tabs.first())?;
            tab.focused_pane_id
                .clone()
                .or_else(|| tab.layout.panes().first().map(|p| p.id.clone()))
        }

        fn refresh_inspector(&mut self, force: bool) {
            let pane = self.focused_pane_id();
            if !force && pane == self.inspector.pane_id {
                return;
            }
            let section = logic::focused_section(&self.session.session).map(|w| w.id.clone());
            self.inspector.commands = pane.as_ref().map(|p| {
                registry_commands::commands_for_pane(&self.state, p.clone(), Some(20), None)
            });
            self.inspector.saved = registry_commands::saved_commands_list(
                &self.state,
                pane.clone(),
                section,
                None,
            );
            self.inspector.ranked =
                registry_commands::registry_ranked_commands(&self.state, Some(10), None);
            self.inspector.pane_id = pane;
            if let Some(ws) = logic::focused_section(&self.session.session) {
                let root = ws.root.clone();
                if !self.git.contains_key(&root) && self.git_pending.insert(root.clone()) {
                    let state = Arc::clone(&self.state);
                    let ui = Arc::clone(&self.ui);
                    std::thread::spawn(move || {
                        let status = crate::worktree_commands::worktree_status(
                            Arc::clone(&ui),
                            &state,
                            root.clone(),
                        )
                        .ok()
                        .flatten();
                        crate::api_host::emit_json(
                            ui.as_ref(),
                            "git-status",
                            &json!({ "root": root, "status": status }),
                        );
                    });
                }
            }
        }

        fn refresh_menu_bar(&mut self) {
            let count = self
                .focused_pane_id()
                .and_then(|p| self.state.monitor.stop_targets(&p))
                .map(|t| t.all.len())
                .unwrap_or(0);
            let next = MenuBarState {
                foreground_process_count: count,
                appearance: self.state.config.load().appearance,
                blocked_count: self.model.blocked_count,
                ..MenuBarState::default()
            };
            if next != self.menu_state {
                self.menu_state = next;
                let _ = set_menu_bar(self.hwnd(), &self.menu_state);
            }
        }

        fn handle_wake(&mut self, ctx: &WindowContext) {
            let mut session_changed = false;
            for event in self.sink.drain_events() {
                match event {
                    UiEvent::SessionUpdated(payload) => {
                        self.apply_payload(*payload);
                        session_changed = true;
                    }
                    UiEvent::RegistryChanged => {
                        self.refresh_registry();
                        self.sessions_window.refresh();
                    }
                    UiEvent::ResumePaneCommand { pane_id, command } => {
                        self.send_resume_command(&pane_id, &command)
                    }
                    UiEvent::Named { name, payload } => self.handle_named(ctx, &name, payload),
                }
            }
            if session_changed {
                self.refresh_menu_bar();
            }
            self.state.ack_rendered_output();
        }

        fn send_resume_command(&mut self, pane_id: &str, command: &str) {
            match self.state.panes.get(pane_id) {
                Ok(host) => {
                    let _ = host.write(format!("{command}\r").as_bytes());
                }
                Err(_) => {
                    self.pending_commands
                        .insert(pane_id.to_string(), command.to_string());
                }
            }
        }

        fn handle_named(&mut self, ctx: &WindowContext, name: &str, payload: Value) {
            match name {
                "notification-toast" => {
                    let title = payload["title"].as_str().unwrap_or("AtlasTerm").to_string();
                    let body = payload["body"].as_str().unwrap_or("").to_string();
                    let pane = payload["paneId"].as_str().map(str::to_string);
                    let now = self.now_ms();
                    self.model.toasts.push(title, body, pane, now);
                    self.arm_toast_timer(ctx);
                }
                "update-available" => {
                    let version = payload["info"]["version"].as_str().map(str::to_string);
                    self.update_url = payload["info"]["downloadUrl"]
                        .as_str()
                        .or_else(|| payload["info"]["download_url"].as_str())
                        .map(str::to_string);
                    let skipped = self.state.config.load().update_skipped_version;
                    if let Some(v) = version
                        .clone()
                        .filter(|v| skipped.as_deref() != Some(v.as_str()))
                    {
                        if !self.update_prompted {
                            self.update_prompted = true;
                            self.modals
                                .push_prompt(None, TerminalPrompt::Update(UpdatePrompt::new(v)));
                        }
                    }
                    self.model.set_update_available(version);
                }
                "tray-tooltip" => {
                    if let (Some(tip), Some(tray)) =
                        (payload.as_str(), self.tray.borrow().as_ref())
                    {
                        let _ = tray.set_tooltip(tip);
                    }
                }
                "focus-main-window" => restore_window(self.hwnd()),
                "config-changed" | "theme-changed" => {
                    let (palette, theme) = themes_for(self.state.config.load().appearance);
                    self.palette = palette;
                    self.theme = theme;
                    self.refresh_menu_bar();
                    self.settings_window.refresh();
                    self.sessions_window.refresh();
                }
                "app-quit" => self.quit(),
                "git-status" => {
                    if let Some(root) = payload["root"].as_str() {
                        let status = serde_json::from_value(payload["status"].clone()).ok();
                        self.git_pending.remove(root);
                        self.git.insert(root.to_string(), status);
                    }
                }
                "update-check-result" => {
                    let text = match payload["status"].as_str() {
                        Some("available") => format!(
                            "AtlasTerm {} is available",
                            payload["info"]["version"].as_str().unwrap_or("")
                        ),
                        Some("upToDate") => "AtlasTerm is up to date".to_string(),
                        _ => "Update check failed".to_string(),
                    };
                    self.set_notice(text);
                }
                "sessions-window-params" | "settings-window-tab" | "show-about"
                    if self.first_run.current().is_some() => {}
                "sessions-window-params" => {
                    let params: SessionsWindowParams =
                        serde_json::from_value(payload).unwrap_or_default();
                    self.sessions_window.open(&self.state, &self.ui, params);
                }
                "settings-window-tab" => {
                    let tab = payload["tab"].as_str().map(SettingsTab::parse);
                    self.settings_window.open(&self.state, &self.ui, tab);
                }
                "show-about" => self.modals.open(Modal::About(AboutModal::new())),
                "shell-notice" => {
                    if let Some(text) = payload.as_str() {
                        self.set_notice(text.to_string());
                    }
                }
                "osc52-write" => {
                    if let (Some(pane), Some(text)) =
                        (payload["paneId"].as_str(), payload["text"].as_str())
                    {
                        self.request_clipboard_write(pane.to_string(), text.to_string());
                    }
                }
                crate::sessions_window::COMMAND_ACTION_EVENT => {
                    let command = payload["command"].as_str().unwrap_or_default().to_string();
                    let cwd = payload["cwd"].as_str().map(str::to_string);
                    match payload["item"].as_str() {
                        Some("insert") => self.run_command(&command, false),
                        Some("run") => self.run_command(&command, true),
                        Some("newTab") => {
                            let p = crate::session_add_tab(
                                &self.state,
                                self.focused_section_id(),
                                cwd.filter(|c| !c.trim().is_empty()),
                                None,
                                None,
                            );
                            if let Some(pane) = p.secondary_id.clone() {
                                self.pending_commands.insert(pane, command);
                            }
                            self.apply_payload(p);
                        }
                        Some("save") => self.save_command(&command),
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        fn arm_toast_timer(&self, ctx: &WindowContext) {
            if let Some(ms) = self.model.toasts.next_expiry_ms(self.now_ms()) {
                ctx.set_timer(TIMER_TOASTS, (ms as u32).max(50));
            }
        }

        fn quit(&mut self) {
            self.quitting = true;
            atlasterm_win::shell_ui::post_close(self.hwnd());
        }

        // ------------------------------------------------------------------ pane lifecycle

        fn launch_ready(&self) -> bool {
            settings_commands::launch_state(&self.state).phase == "ready"
        }

        /// Spawns a ConPTY for every visible pane that has none yet.
        fn ensure_pane(&mut self, pane: &atlasterm_core::session::Pane, cols: u16, rows: u16) {
            if self.spawn_failed.contains(&pane.id) {
                return;
            }
            if let Ok(host) = self.state.panes.get(&pane.id) {
                if self.pane_sizes.get(&pane.id) != Some(&(cols, rows)) {
                    host.request_resize(PaneSize::clamped(cols, rows));
                    self.pane_sizes.insert(pane.id.clone(), (cols, rows));
                }
                return;
            }
            if !self.launch_ready() {
                return;
            }
            let request = PaneSpawnRequest {
                pane_id: Some(pane.id.clone()),
                shell: pane.shell.clone(),
                args: (!pane.shell_args.is_empty()).then(|| pane.shell_args.clone()),
                cwd: Some(pane.cwd.clone()),
                cols,
                rows,
                env: Default::default(),
                output_limit_kb: None,
            };
            match crate::pane_spawn(&self.ui, &self.state, &self.rt, request) {
                Ok(_) => {
                    self.pane_sizes.insert(pane.id.clone(), (cols, rows));
                    if let Some(cmd) = self.pending_commands.remove(&pane.id) {
                        if let Ok(host) = self.state.panes.get(&pane.id) {
                            let _ = host.write(format!("{cmd}\r").as_bytes());
                        }
                    }
                }
                Err(err) => {
                    warn!(pane = %pane.id, error = %err, "pane spawn failed");
                    self.spawn_failed.insert(pane.id.clone());
                    self.set_notice(format!("Could not start shell: {err}"));
                }
            }
        }

        fn write_focused(&mut self, bytes: &[u8]) {
            if let Some(pane) = self.focused_pane_id() {
                self.write_pane(&pane, bytes);
            }
        }

        /// Writes input to a pane unless a terminal safety prompt holds that pane's input.
        fn write_pane(&mut self, pane: &str, bytes: &[u8]) {
            if self.modals.holds_input_for(pane) {
                return;
            }
            if let Ok(host) = self.state.panes.get(pane) {
                let _ = host.scroll_viewport(isize::MIN / 2);
            }
            let text = String::from_utf8_lossy(bytes).to_string();
            let _ = crate::write_pane_input(
                &self.state.panes,
                &self.state.registry,
                &self.state.input_buffers,
                pane,
                &text,
            );
        }

        // ------------------------------------------------------------------ commands

        fn focused_section_id(&self) -> Option<String> {
            logic::focused_section(&self.session.session).map(|w| w.id.clone())
        }

        fn selected_tab_id(&self) -> Option<String> {
            let ws = logic::focused_section(&self.session.session)?;
            ws.selected_tab_id.clone().or_else(|| ws.tabs.first().map(|t| t.id.clone()))
        }

        fn exec(&mut self, cmd: ShellCommand) {
            match self.model.apply(cmd) {
                ShellEffect::Repaint => {
                    if matches!(cmd, ShellCommand::ToggleSidebar) {
                        let p = crate::session_toggle_sidebar(&self.state);
                        self.apply_payload(p);
                    } else if matches!(cmd, ShellCommand::ToggleInspector) {
                        let p = crate::session_toggle_inspector(&self.state);
                        self.apply_payload(p);
                    } else if matches!(cmd, ShellCommand::ShowCommands) {
                        self.refresh_inspector(true);
                    }
                }
                ShellEffect::ApplyGrid(preset) => self.apply_grid(preset),
                ShellEffect::Dispatch(other) => self.dispatch(other),
            }
        }

        fn apply_grid(&mut self, preset: GridPreset) {
            let orientation = if preset == GridPreset::TwoStacked {
                GridOrientation::Vertical
            } else {
                GridOrientation::Horizontal
            };
            let p = crate::session_set_layout(
                &self.state,
                preset.slot_count() as u8,
                Some(orientation),
                None,
            );
            self.apply_payload(p);
        }

        fn dispatch(&mut self, cmd: ShellCommand) {
            use ShellCommand as C;
            let state = Arc::clone(&self.state);
            let payload = match cmd {
                C::NewSession => Some(crate::session_add_tab(
                    &state,
                    self.focused_section_id(),
                    None,
                    None,
                    None,
                )),
                C::ClosePane => self
                    .focused_pane_id()
                    .map(|p| crate::session_close_pane(&state, p)),
                C::CloseTab => self
                    .selected_tab_id()
                    .map(|t| crate::session_close_tab(&state, t)),
                C::FocusPane(dir) => Some(crate::session_focus_pane_direction(&state, dir)),
                C::NextTab => Some(crate::session_select_tab_offset(&state, 1)),
                C::PreviousTab => Some(crate::session_select_tab_offset(&state, -1)),
                C::SelectTab(i) => Some(crate::session_select_tab_index(&state, i)),
                C::NextSection => Some(crate::session_focus_section_offset(&state, 1)),
                C::PreviousSection => Some(crate::session_focus_section_offset(&state, -1)),
                C::ExpandSession => Some(crate::session_expand_session(&state, None)),
                C::RenameTab => {
                    if let Some(tab) = self.selected_tab_id() {
                        self.begin_edit(EditKind::Tab(tab));
                    }
                    None
                }
                C::JumpToNextBlocked => {
                    tray::jump_to_next_blocked(&state, self.ui.as_ref());
                    None
                }
                C::NewSection => {
                    self.open_new_section(None);
                    None
                }
                C::OpenFolder => {
                    self.open_folder_as_section();
                    None
                }
                C::NewAgent => {
                    self.open_new_agent(None);
                    None
                }
                C::NewWorktree => {
                    self.open_new_worktree();
                    None
                }
                C::SessionsWindow => {
                    self.open_aux_window(AuxWindow::Sessions);
                    None
                }
                C::Settings => {
                    self.open_aux_window(AuxWindow::Settings);
                    None
                }
                C::Copy | C::SaveSelectionAsCommand => {
                    self.set_notice("No selection");
                    None
                }
                C::Paste | C::PasteSelection => {
                    if let Ok(text) = atlasterm_win::clipboard::read_text() {
                        self.paste_text(text);
                    }
                    None
                }
                C::Interrupt => {
                    self.stop_process(StopSignal::Interrupt);
                    None
                }
                C::ToggleSidebar
                | C::ToggleInspector
                | C::ShowCommands
                | C::LayoutSideBySide
                | C::LayoutStacked
                | C::LayoutThreeColumns
                | C::LayoutFourGrid => None,
            };
            if let Some(p) = payload {
                self.apply_payload(p);
            }
        }

        /// `Ctrl+Shift+O`: pick a folder, then confirm it in the New Section… modal.
        fn open_folder_as_section(&mut self) {
            if let Ok(Some(folder)) = settings_commands::default_folder_pick(Some(self.hwnd()), None)
            {
                self.open_new_section(Some(folder));
            }
        }

        fn stop_process(&mut self, signal: StopSignal) {
            let Some(pane) = self.focused_pane_id() else {
                return;
            };
            let Some(targets) = self.state.monitor.stop_targets(&pane) else {
                self.set_notice("No foreground process");
                return;
            };
            if signal == StopSignal::Kill
                && logic::force_kill_needs_confirmation(targets.all.len())
                && self.force_kill_confirm.is_none()
            {
                self.force_kill_confirm = Some((pane, targets.all.len()));
                return;
            }
            self.force_kill_confirm = None;
            match crate::pane_stop_process(&self.state, pane.clone(), signal) {
                Ok(result) => {
                    self.stop = Some(StopCountdown {
                        pane_id: pane,
                        leader: result.leader_name,
                        deadline_ms: self.now_ms() + STOP_COUNTDOWN_MS,
                    });
                }
                Err(err) => self.set_notice(err),
            }
        }

        fn begin_edit(&mut self, kind: EditKind) {
            let current = match &kind {
                EditKind::Section(id) => self
                    .session
                    .session
                    .workspaces
                    .iter()
                    .find(|w| &w.id == id)
                    .map(|w| w.name.clone()),
                EditKind::Tab(id) => self
                    .session
                    .session
                    .workspaces
                    .iter()
                    .flat_map(|w| w.tabs.iter())
                    .find(|t| &t.id == id)
                    .map(|t| t.display_title()),
            }
            .unwrap_or_default();
            let mut input = TextInputState::single_line(&current);
            input.select_all();
            if let EditKind::Section(id) = &kind {
                self.model.rename.begin_rename(id);
            }
            self.editing = Some(Editing { kind, input });
        }

        fn commit_edit(&mut self, text: Option<String>) {
            let Some(edit) = self.editing.take() else {
                return;
            };
            self.model.rename.finish_rename();
            let Some(text) = text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) else {
                return;
            };
            let p = match edit.kind {
                EditKind::Section(id) => crate::session_rename_section(&self.state, id, text),
                EditKind::Tab(id) => crate::session_rename_tab(&self.state, id, Some(text)),
            };
            self.apply_payload(p);
        }

        fn menu_command(&mut self, cmd: MenuCommand) {
            use MenuCommand as M;
            let context = self.context.take();
            let shell = match cmd {
                M::NewSession => Some(ShellCommand::NewSession),
                M::NewAgent => Some(ShellCommand::NewAgent),
                M::NewWorktree => Some(ShellCommand::NewWorktree),
                M::NewSection => Some(ShellCommand::NewSection),
                M::OpenFolder => Some(ShellCommand::OpenFolder),
                M::ClosePane => Some(ShellCommand::ClosePane),
                M::CloseTab => Some(ShellCommand::CloseTab),
                M::Copy => Some(ShellCommand::Copy),
                M::Paste => Some(ShellCommand::Paste),
                M::PasteSelection => Some(ShellCommand::PasteSelection),
                M::SaveSelectionAsCommand => Some(ShellCommand::SaveSelectionAsCommand),
                M::Settings => Some(ShellCommand::Settings),
                M::ToggleSidebar => Some(ShellCommand::ToggleSidebar),
                M::ToggleInspector => Some(ShellCommand::ToggleInspector),
                M::ShowCommands => Some(ShellCommand::ShowCommands),
                M::SessionsWindow => Some(ShellCommand::SessionsWindow),
                M::NextSection => Some(ShellCommand::NextSection),
                M::PreviousSection => Some(ShellCommand::PreviousSection),
                M::LayoutSideBySide => Some(ShellCommand::LayoutSideBySide),
                M::LayoutStacked => Some(ShellCommand::LayoutStacked),
                M::LayoutThreeColumns => Some(ShellCommand::LayoutThreeColumns),
                M::LayoutFourGrid => Some(ShellCommand::LayoutFourGrid),
                M::ExpandSession => Some(ShellCommand::ExpandSession),
                M::JumpToNextBlocked => Some(ShellCommand::JumpToNextBlocked),
                M::RenameTab => match context {
                    Some(Target::Tab(ref id)) => {
                        self.begin_edit(EditKind::Tab(id.clone()));
                        None
                    }
                    _ => Some(ShellCommand::RenameTab),
                },
                _ => None,
            };
            if let Some(shell) = shell {
                self.exec(shell);
                return;
            }
            let section_ctx = match &context {
                Some(Target::Section(id)) => Some(id.clone()),
                _ => self.focused_section_id(),
            };
            let state = Arc::clone(&self.state);
            let payload = match cmd {
                M::Exit => {
                    self.quit();
                    None
                }
                M::SelectAll | M::ClearScrollback => {
                    self.set_notice("Not available yet");
                    None
                }
                M::Appearance(mode) => {
                    let mut patch = serde_json::Map::new();
                    patch.insert("appearance".into(), json!(appearance_str(mode)));
                    let _ = settings_commands::config_update(&self.ui, &state, patch);
                    None
                }
                M::RenameSection => {
                    if let Some(id) = section_ctx {
                        self.begin_edit(EditKind::Section(id));
                    }
                    None
                }
                M::SetDefaultFolder => {
                    let picked =
                        settings_commands::default_folder_pick(Some(self.hwnd()), None);
                    match (section_ctx, picked) {
                        (Some(id), Ok(Some(folder))) => {
                            Some(crate::session_set_section_folder(&state, id, folder))
                        }
                        _ => None,
                    }
                }
                M::RevealInExplorer => {
                    if let Some(ws) = section_ctx.as_deref().and_then(|id| {
                        self.session.session.workspaces.iter().find(|w| w.id == id)
                    }) {
                        let _ =
                            atlasterm_win::shell_ui::open_folder(std::path::Path::new(&ws.root));
                    }
                    None
                }
                M::RemoveSection => {
                    if let Some(id) = section_ctx {
                        self.open_remove_section(&id);
                    }
                    None
                }
                M::RemoveWorktree => {
                    self.open_remove_worktree(section_ctx);
                    None
                }
                M::StopProcess(signal) => {
                    self.stop_process(signal);
                    None
                }
                M::CheckForUpdates => {
                    let ui = Arc::clone(&self.ui);
                    std::thread::spawn(move || {
                        if let Ok(result) = crate::update_service::update_check_now(&state) {
                            crate::api_host::emit_json(
                                ui.as_ref(),
                                "update-check-result",
                                &result,
                            );
                        }
                    });
                    None
                }
                M::About => {
                    self.modals.open(Modal::About(AboutModal::new()));
                    None
                }
                M::SplitRight | M::SplitDown => {
                    let pane = match &context {
                        Some(Target::Pane(id)) => Some(id.clone()),
                        _ => self.focused_pane_id(),
                    };
                    let axis = if cmd == M::SplitRight {
                        Axis::Horizontal
                    } else {
                        Axis::Vertical
                    };
                    pane.map(|p| crate::session_split_pane(&state, p, axis, None, None))
                }
                M::MoveToTab => self.move_pane_to_tab(context.as_ref()),
                M::NewSessionInSection => {
                    Some(crate::session_add_tab(&state, section_ctx, None, None, None))
                }
                M::OpenSession => match &context {
                    Some(Target::SessionRow { tab, .. }) => {
                        Some(crate::session_select_tab(&state, tab.clone()))
                    }
                    _ => None,
                },
                M::RenameSession => {
                    if let Some(Target::SessionRow { tab, .. }) = &context {
                        self.begin_edit(EditKind::Tab(tab.clone()));
                    }
                    None
                }
                M::CloseSession => match &context {
                    Some(Target::SessionRow { tab, .. }) => {
                        Some(crate::session_close_tab(&state, tab.clone()))
                    }
                    _ => None,
                },
                M::InsertCommand | M::RunCommand | M::CopyCommand => {
                    if let Some(text) = self.command_text(context.as_ref()) {
                        match cmd {
                            M::CopyCommand => {
                                let _ = atlasterm_win::clipboard::write_text(&text);
                            }
                            M::RunCommand => self.run_command(&text, true),
                            _ => self.run_command(&text, false),
                        }
                    }
                    None
                }
                M::SaveAsCommand => {
                    if let Some(text) = self.command_text(context.as_ref()) {
                        self.save_command(&text);
                    }
                    None
                }
                M::EditCommand => {
                    self.set_notice("Command editor: coming soon");
                    None
                }
                M::DeleteCommand => {
                    if let Some(Target::SavedRow(i)) = context {
                        self.delete_saved(i);
                    }
                    None
                }
                _ => None,
            };
            if let Some(p) = payload {
                self.apply_payload(p);
            }
        }

        fn move_pane_to_tab(&mut self, context: Option<&Target>) -> Option<SessionStatePayload> {
            let (tab, slot) = match context {
                Some(Target::MoveToTab { tab, slot }) => (tab.clone(), *slot),
                Some(Target::Pane(pane)) => {
                    let ws = self.session.session.workspace_for_pane(pane)?;
                    let tab = ws
                        .tabs
                        .iter()
                        .find(|t| t.layout.panes().iter().any(|p| &p.id == pane))?;
                    let slot = tab.layout.panes().iter().position(|p| &p.id == pane)?;
                    (tab.id.clone(), slot)
                }
                _ => return None,
            };
            Some(crate::session_clear_slot(&self.state, tab, slot))
        }

        fn command_text(&self, target: Option<&Target>) -> Option<String> {
            match target? {
                Target::SavedRow(i) => self.inspector.saved.get(*i).map(|s| s.text.clone()),
                Target::RecentCmd(i) => self
                    .inspector
                    .commands
                    .as_ref()
                    .and_then(|c| c.recent_unique.get(*i))
                    .map(|c| c.command.clone()),
                Target::HistoryRow(i) => {
                    self.inspector.ranked.get(*i).map(|r| r.command.clone())
                }
                _ => None,
            }
        }

        /// Click inserts the text at the prompt; `enter` also runs it.
        fn run_command(&mut self, text: &str, enter: bool) {
            if let Some(pane) = self.focused_pane_id() {
                match registry_commands::saved_command_run(
                    &self.state,
                    pane,
                    text.to_string(),
                    enter,
                ) {
                    Ok(()) => self.set_notice(if enter {
                        format!("Ran: {}", short(text, 60))
                    } else {
                        format!("Inserted: {}", short(text, 60))
                    }),
                    Err(err) => self.set_notice(err),
                }
            }
        }

        fn save_command(&mut self, text: &str) {
            let session_id = self.inspector.commands.as_ref().and_then(|c| c.session_id.clone());
            let name = registry_commands::selection_to_command(text.to_string()).default_name;
            registry_commands::saved_command_save(
                self.ui.as_ref(),
                &self.state,
                registry_commands::SaveCommandInput {
                    id: None,
                    scope: if session_id.is_some() {
                        SavedCommandScope::Session
                    } else {
                        SavedCommandScope::All
                    },
                    owner: session_id,
                    name,
                    text: text.to_string(),
                    source_command_id: None,
                },
            );
            self.set_notice("Saved command");
        }

        fn delete_saved(&mut self, index: usize) {
            if let Some(saved) = self.inspector.saved.get(index).cloned() {
                if registry_commands::saved_command_delete(
                    self.ui.as_ref(),
                    &self.state,
                    saved.id.clone(),
                ) {
                    self.undo = Some((saved, self.now_ms() + UNDO_WINDOW_MS));
                    self.set_notice("Command deleted \u{00B7} Ctrl+Z to undo");
                }
            }
        }

        fn undo_delete(&mut self) -> bool {
            let now = self.now_ms();
            match self.undo.take() {
                Some((saved, until)) if now <= until => {
                    registry_commands::saved_command_save(
                        self.ui.as_ref(),
                        &self.state,
                        registry_commands::SaveCommandInput {
                            id: Some(saved.id),
                            scope: saved.scope,
                            owner: saved.owner,
                            name: saved.name,
                            text: saved.text,
                            source_command_id: saved.source_command_id,
                        },
                    );
                    self.set_notice("Restored command");
                    true
                }
                _ => false,
            }
        }

        // ------------------------------------------------------------------ mouse

        fn target_at(&self, p: Point) -> Option<Target> {
            self.hits
                .iter()
                .rev()
                .find(|(r, _)| r.contains(p))
                .map(|(_, t)| t.clone())
        }

        fn mouse_down(&mut self, ctx: &WindowContext, p: Point, double: bool, m: Modifiers) {
            self.pointer = p;
            if self.editing.is_some() {
                let input_target = self.target_at(p);
                let keep = matches!(
                    (&input_target, self.editing.as_ref().map(|e| &e.kind)),
                    (Some(Target::Section(a)), Some(EditKind::Section(b))) if a == b
                );
                if !keep {
                    let text = self.editing.as_ref().map(|e| e.input.text().to_string());
                    self.commit_edit(text);
                }
            }
            let layout = self.layout();
            match layout.hit_test(p) {
                Some(ShellHit::SidebarResizer) => {
                    self.drag = Some(Drag::Sidebar);
                    return;
                }
                Some(ShellHit::InspectorResizer) => {
                    self.drag = Some(Drag::Inspector);
                    return;
                }
                Some(ShellHit::RecentResizer) => {
                    self.drag = Some(Drag::Recent {
                        start_y: p.y,
                        start_h: self.model.recent_height,
                    });
                    return;
                }
                Some(ShellHit::ToolbarButton(b)) => {
                    self.toolbar(ctx, b, p);
                    return;
                }
                Some(ShellHit::BannerDownload) => {
                    if let Some(notice) = self.state.updates.current_notice() {
                        // Re-check the AtlasSuite allow-list, then hand off to the browser.
                        let url = notice.info.download_url;
                        if atlasterm_core::update::UpdatePolicy::is_allowed_download(&url) {
                            let _ = atlasterm_win::shell_ui::open_url(&url);
                        }
                    }
                    return;
                }
                Some(ShellHit::BannerDismiss) => {
                    self.model.dismiss_banner();
                    return;
                }
                _ => {}
            }
            let Some(target) = self.target_at(p) else {
                return;
            };
            let now = self.now_ms();
            let state = Arc::clone(&self.state);
            let payload = match target.clone() {
                Target::Section(id) => {
                    // Press-and-hold 3 s renames; a plain click focuses on release.
                    self.model.rename.press(&id, p, now);
                    ctx.set_timer(TIMER_HOLD, 50);
                    None
                }
                Target::RepoGroup(root) => {
                    if !self.collapsed_groups.remove(&root) {
                        self.collapsed_groups.insert(root);
                    }
                    None
                }
                Target::SessionRow { tab, .. } => {
                    self.drag = Some(Drag::Tab { tab: tab.clone() });
                    Some(crate::session_select_tab(&state, tab))
                }
                Target::MissingFolder => {
                    if let Ok(Some(folder)) =
                        settings_commands::default_folder_pick(Some(self.hwnd()), None)
                    {
                        let _ = settings_commands::default_folder_set(
                            self.ui.as_ref(),
                            &state,
                            Some(folder),
                        );
                    }
                    None
                }
                Target::Recent(id) => {
                    match registry_commands::registry_resume_session(
                        self.ui.as_ref(),
                        &state,
                        id,
                        None,
                    ) {
                        Ok(r) => r.session_payload,
                        Err(err) => {
                            self.set_notice(err);
                            None
                        }
                    }
                }
                Target::RecentShowAll => {
                    let _ = registry_commands::open_sessions_window(self.ui.as_ref(), None);
                    None
                }
                Target::Tab(id) => {
                    if double {
                        self.begin_edit(EditKind::Tab(id));
                        None
                    } else {
                        self.drag = Some(Drag::Tab { tab: id.clone() });
                        Some(crate::session_select_tab(&state, id))
                    }
                }
                Target::TabClose(id) => Some(crate::session_close_tab(&state, id)),
                Target::TabAdd => Some(crate::session_add_tab(
                    &state,
                    self.focused_section_id(),
                    None,
                    None,
                    None,
                )),
                Target::Pane(id) => Some(crate::session_focus_pane(&state, id)),
                Target::MoveToTab { .. } => self.move_pane_to_tab(Some(&target)),
                Target::SlotOpen { tab, slot } => {
                    let candidate = self
                        .session
                        .session
                        .workspaces
                        .iter()
                        .flat_map(|w| w.tabs.iter())
                        .filter(|t| t.id != tab && t.grid_shape.is_none())
                        .flat_map(|t| t.layout.panes())
                        .map(|p| p.id.clone())
                        .next();
                    match candidate {
                        Some(pane) => Some(crate::session_fill_slot(&state, tab, slot, pane)),
                        None => {
                            self.set_notice("No open session to place");
                            None
                        }
                    }
                }
                Target::SlotNew { tab, slot } => {
                    self.open_new_agent(Some((tab, slot)));
                    None
                }
                Target::SlotPast { section, tab, slot } => {
                    let _ = registry_commands::open_sessions_window(
                        self.ui.as_ref(),
                        Some(SessionsWindowParams {
                            pick_target: Some(PickSlotTarget {
                                section_id: section,
                                tab_id: tab,
                                slot,
                            }),
                            ..SessionsWindowParams::default()
                        }),
                    );
                    None
                }
                Target::Divider(d) => {
                    self.drag = Some(Drag::Divider(d));
                    None
                }
                Target::InspectorTab(tab) => {
                    self.model.inspector_tab = tab;
                    None
                }
                Target::InspectorSection(name) => {
                    if !self.collapsed_inspector.remove(name) {
                        self.collapsed_inspector.insert(name);
                    }
                    None
                }
                Target::Action(action) => self.inspector_action(action),
                Target::SavedAdd => {
                    let last = self
                        .inspector
                        .commands
                        .as_ref()
                        .and_then(|c| c.commands.first())
                        .map(|c| c.command.clone());
                    match last {
                        Some(text) => self.save_command(&text),
                        None => self.set_notice("No command to save yet"),
                    }
                    None
                }
                Target::SavedRow(i) => {
                    self.inspector.focused_saved = Some(i);
                    if let Some(text) = self.inspector.saved.get(i).map(|s| s.text.clone()) {
                        self.run_command(&text, m.ctrl);
                    }
                    None
                }
                Target::SavedRemove(i) => {
                    self.delete_saved(i);
                    None
                }
                Target::RecentCmd(i) => {
                    if let Some(text) = self.command_text(Some(&Target::RecentCmd(i))) {
                        self.run_command(&text, true);
                    }
                    None
                }
                Target::RecentCmdBookmark(i) | Target::HistoryStar(i) => {
                    let row = if matches!(target, Target::RecentCmdBookmark(_)) {
                        Target::RecentCmd(i)
                    } else {
                        Target::HistoryRow(i)
                    };
                    if let Some(text) = self.command_text(Some(&row)) {
                        match self.inspector.saved.iter().position(|s| s.text == text) {
                            Some(idx) => self.delete_saved(idx),
                            None => self.save_command(&text),
                        }
                    }
                    None
                }
                Target::HistoryRow(i) => {
                    if double {
                        if let Some(text) = self.command_text(Some(&Target::HistoryRow(i))) {
                            self.run_command(&text, m.ctrl);
                        }
                    } else if self.inspector.history_expanded == Some(i) {
                        self.inspector.history_expanded = None;
                    } else {
                        self.inspector.history_expanded = Some(i);
                    }
                    None
                }
                Target::Toast(id) => self
                    .model
                    .toasts
                    .click(id)
                    .map(|pane| crate::session_focus_pane(&state, pane)),
                Target::ForceKill(yes) => {
                    if yes {
                        self.stop_process(StopSignal::Kill);
                    }
                    self.force_kill_confirm = None;
                    None
                }
            };
            if let Some(p) = payload {
                self.apply_payload(p);
            }
        }

        fn inspector_action(&mut self, action: &str) -> Option<SessionStatePayload> {
            let pane = self.focused_pane_id()?;
            match action {
                "focus" => Some(crate::session_focus_pane(&self.state, pane)),
                "enter" => {
                    self.write_focused(b"\r");
                    None
                }
                "y" => {
                    self.write_focused(b"y\r");
                    None
                }
                "stop" => {
                    self.stop_process(StopSignal::Interrupt);
                    None
                }
                "resume" => {
                    let record = registry_commands::registry_pane_session(&self.state, pane)?;
                    registry_commands::registry_resume_session(
                        self.ui.as_ref(),
                        &self.state,
                        record.id,
                        None,
                    )
                    .ok()
                    .and_then(|r| r.session_payload)
                }
                "history" => {
                    let record =
                        registry_commands::registry_pane_session(&self.state, pane.clone());
                    let _ = registry_commands::open_sessions_window(
                        self.ui.as_ref(),
                        Some(SessionsWindowParams {
                            session_id: record.map(|r| r.id),
                            ..SessionsWindowParams::default()
                        }),
                    );
                    None
                }
                "remove-worktree" => {
                    self.open_remove_worktree(None);
                    None
                }
                _ => None,
            }
        }

        fn toolbar(&mut self, ctx: &WindowContext, button: ToolbarButton, p: Point) {
            match button {
                ToolbarButton::SidebarToggle => self.exec(ShellCommand::ToggleSidebar),
                ToolbarButton::InspectorToggle => self.exec(ShellCommand::ToggleInspector),
                ToolbarButton::NewSession => self.exec(ShellCommand::NewSession),
                ToolbarButton::ShellDropdown => self.shell_dropdown(ctx, p),
                ToolbarButton::Layout(preset) => self.apply_grid(preset),
                ToolbarButton::Expand => self.exec(ShellCommand::ExpandSession),
                ToolbarButton::BlockedCapsule => self.exec(ShellCommand::JumpToNextBlocked),
                ToolbarButton::Settings => self.exec(ShellCommand::Settings),
            }
        }

        fn screen_point(&self, ctx: &WindowContext, p: Point) -> (i32, i32) {
            let scale = ctx.dpi() as f32 / 96.0;
            atlasterm_win::shell_ui::client_to_screen(
                ctx.hwnd(),
                (p.x * scale) as i32,
                (p.y * scale) as i32,
            )
        }

        fn shell_dropdown(&mut self, ctx: &WindowContext, p: Point) {
            let shells = crate::shells_list(&self.state);
            let items: Vec<atlasterm_win::menus::RawMenuItem> = shells
                .iter()
                .enumerate()
                .map(|(i, s)| atlasterm_win::menus::RawMenuItem::Item {
                    id: 0x6000 + i as u32,
                    label: if s.is_default {
                        format!("{} (default)", s.name)
                    } else {
                        s.name.clone()
                    },
                    enabled: true,
                })
                .collect();
            let (x, y) = self.screen_point(ctx, p);
            if let Ok(Some(id)) =
                atlasterm_win::menus::track_raw_popup_id(ctx.hwnd(), &items, x, y)
            {
                if let Some(shell) = shells.get((id - 0x6000) as usize) {
                    let payload = crate::session_add_tab(
                        &self.state,
                        self.focused_section_id(),
                        None,
                        Some(shell.id.clone()),
                        None,
                    );
                    self.apply_payload(payload);
                }
            }
        }

        fn right_click(&mut self, ctx: &WindowContext, p: Point) {
            let Some(target) = self.target_at(p) else {
                return;
            };
            let kind = match &target {
                Target::Pane(_) => ContextMenuKind::TerminalPane,
                Target::Tab(_) => ContextMenuKind::Tab,
                Target::Section(_) => ContextMenuKind::SidebarSection,
                Target::SessionRow { .. } => ContextMenuKind::SidebarSession,
                Target::SavedRow(_) | Target::RecentCmd(_) | Target::HistoryRow(_) => {
                    ContextMenuKind::CommandRow
                }
                _ => return,
            };
            let mut menu_state = self.menu_state;
            menu_state.command_row_saved = matches!(target, Target::SavedRow(_));
            menu_state.section_is_worktree = match &target {
                Target::Section(id) => self
                    .session
                    .session
                    .workspaces
                    .iter()
                    .any(|w| &w.id == id && w.is_worktree),
                _ => false,
            };
            if let Target::Pane(id) = &target {
                let payload = crate::session_focus_pane(&self.state, id.clone());
                self.apply_payload(payload);
                menu_state.foreground_process_count = self
                    .state
                    .monitor
                    .stop_targets(id)
                    .map(|t| t.all.len())
                    .unwrap_or(0);
            }
            let (x, y) = self.screen_point(ctx, p);
            let nodes = context_menu(kind, &menu_state);
            if let Ok(Some(cmd)) = track_context_menu(ctx.hwnd(), &nodes, x, y) {
                self.context = Some(target);
                self.menu_command(cmd);
            }
        }

        fn mouse_move(&mut self, p: Point) -> bool {
            self.pointer = p;
            self.model.rename.pointer_move(p);
            match self.drag.clone() {
                Some(Drag::Sidebar) => self.model.drag_sidebar_to(p.x),
                Some(Drag::Inspector) => self.model.drag_inspector_to(self.width, p.x),
                Some(Drag::Recent { start_y, start_h }) => {
                    self.model.recent_height = (start_h + (start_y - p.y)).max(60.0);
                }
                Some(Drag::Divider(d)) => {
                    let ratio = ratio_for_drag(d.parent, d.axis, p);
                    let payload = crate::session_set_ratio(&self.state, d.split_id.clone(), ratio);
                    self.apply_payload(payload);
                }
                Some(Drag::Tab { .. }) => {}
                None => return false,
            }
            true
        }

        fn mouse_up(&mut self, ctx: &WindowContext, p: Point) {
            if let Some(Drag::Tab { tab }) = self.drag.take() {
                if let Some(Target::Section(section)) = self.target_at(p) {
                    let payload = crate::session_move_tab(&self.state, tab, section);
                    self.apply_payload(payload);
                }
            }
            let now = self.now_ms();
            let held_target = match self.target_at(p) {
                Some(Target::Section(id)) => Some(id),
                _ => None,
            };
            let was_pending = self.model.rename.remaining_ms(now).is_some();
            self.model.rename.release(now);
            ctx.kill_timer(TIMER_HOLD);
            if let Some(id) = self.model.rename.renaming().map(str::to_string) {
                if self.editing.is_none() {
                    self.begin_edit(EditKind::Section(id));
                }
            } else if was_pending {
                if let Some(id) = held_target {
                    let payload = crate::session_focus_section(&self.state, id);
                    self.apply_payload(payload);
                }
            }
        }

        // ------------------------------------------------------------------ keyboard

        fn key_down(&mut self, vk: u16, m: Modifiers) -> bool {
            if self.modals.is_open() {
                let effect = self.modals.key_down(vk, m.ctrl, m.shift, m.alt, &mut SystemClipboard);
                self.run_modal_effect(effect);
                return true;
            }
            if let Some(edit) = self.editing.as_mut() {
                if let Some(key) = text_key(vk) {
                    match edit.input.handle_key(key, mods_to_text(m), &mut SystemClipboard) {
                        TextInputOutcome::Commit(text) => self.commit_edit(Some(text)),
                        TextInputOutcome::Cancel => {
                            self.editing = None;
                            self.model.rename.finish_rename();
                        }
                        _ => {}
                    }
                    return true;
                }
                if m.ctrl && vk == 0x41 {
                    edit.input.select_all();
                    return true;
                }
                return false;
            }
            if self.force_kill_confirm.is_some() && vk == 0x1B {
                self.force_kill_confirm = None;
                return true;
            }
            // Ctrl+Z undoes a saved-command delete within 10 s; otherwise it reaches the pane.
            if m.ctrl && !m.shift && !m.alt && vk == 0x5A && self.undo.is_some() && self.undo_delete() {
                return true;
            }
            let tm = mods_to_term(m);
            match route_key(vk, tm) {
                KeyRoute::Command(cmd) => {
                    self.exec(cmd);
                    true
                }
                KeyRoute::Forward => {
                    if let Some(bytes) = encode_for_pane(vk, tm, false) {
                        self.write_focused(&bytes);
                    }
                    false
                }
            }
        }

        fn char_input(&mut self, ch: char) -> bool {
            if self.modals.is_open() {
                let effect = self.modals.char_input(ch);
                self.run_modal_effect(effect);
                return true;
            }
            if let Some(edit) = self.editing.as_mut() {
                if !ch.is_control() {
                    edit.input.insert_char(ch);
                }
                return true;
            }
            // Control characters were already encoded on WM_KEYDOWN.
            if ch.is_control() {
                return false;
            }
            let mut buf = [0u8; 4];
            self.write_focused(ch.encode_utf8(&mut buf).as_bytes());
            false
        }

        // ------------------------------------------------------------------ tray / close

        fn tray_event(&mut self, lparam: isize) {
            let Some(mouse) = decode_tray_callback(lparam) else {
                return;
            };
            let hwnd = self.hwnd();
            let outcome = match mouse {
                TrayMouse::LeftClick => {
                    tray::handle_left_click(&self.state, self.ui.as_ref(), window_shown(hwnd))
                }
                TrayMouse::RightClick => {
                    let entries = build_tray_menu(&self.state.sessions.snapshot().session);
                    let chosen = self
                        .tray
                        .borrow()
                        .as_ref()
                        .and_then(|t| t.show_menu(&entries).ok().flatten());
                    match chosen {
                        Some(cmd) => {
                            if tray_command_close_action(&cmd) == Some(CloseAction::Shutdown) {
                                TrayOutcome::Quit
                            } else {
                                tray::handle_tray_command(&self.state, self.ui.as_ref(), cmd)
                            }
                        }
                        None => TrayOutcome::None,
                    }
                }
            };
            match outcome {
                TrayOutcome::None => {}
                TrayOutcome::ShowWindow => restore_window(hwnd),
                TrayOutcome::NewAgent | TrayOutcome::OpenSettings
                    if self.first_run.current().is_some() =>
                {
                    // First-run gates block the shell until they are answered.
                    restore_window(hwnd);
                }
                TrayOutcome::NewAgent => {
                    restore_window(hwnd);
                    self.exec(ShellCommand::NewAgent);
                }
                TrayOutcome::OpenSettings => {
                    restore_window(hwnd);
                    self.exec(ShellCommand::Settings);
                }
                TrayOutcome::Quit => self.quit(),
            }
        }

        // ------------------------------------------------------------------ painting

        fn hit(&mut self, rect: Rect, target: Target) {
            self.hits.push((rect, target));
        }

        fn dot_color(&self, state: Option<AgentState>) -> Rgb {
            match state {
                Some(AgentState::Blocked) => self.palette.blocked,
                Some(AgentState::Working) => self.palette.working,
                Some(AgentState::Done) => self.palette.done,
                _ => self.palette.muted,
            }
        }

        fn text(&self, painter: &mut D2DPainter, text: &str, rect: Rect, color: Rgb) {
            let r = Rect::new(rect.x, rect.y + (rect.height - 16.0) / 2.0, rect.width, 16.0);
            painter.draw_text_clipped(
                text,
                UiFont::Regular(UiFontSize::S12),
                r,
                color,
                TextAlign::Leading,
            );
        }

        fn text_font(
            &self,
            painter: &mut D2DPainter,
            text: &str,
            rect: Rect,
            color: Rgb,
            font: UiFont,
            align: TextAlign,
        ) {
            let r = Rect::new(rect.x, rect.y + (rect.height - 16.0) / 2.0, rect.width, 16.0);
            painter.draw_text_clipped(text, font, r, color, align);
        }

        fn dot(&self, painter: &mut D2DPainter, center: Point, color: Rgb) {
            painter.fill_rounded_rect(
                Rect::new(center.x - 4.0, center.y - 4.0, 8.0, 8.0),
                4.0,
                color,
            );
        }

        fn paint_toolbar(&mut self, painter: &mut D2DPainter, l: &ShellLayout) {
            let pal = self.palette;
            painter.fill_rect(l.toolbar, pal.panel);
            painter.draw_line(
                Point::new(l.toolbar.x, l.toolbar.bottom() - 0.5),
                Point::new(l.toolbar.right(), l.toolbar.bottom() - 0.5),
                pal.border,
                1.0,
            );
            painter.draw_icon(IconKind::Sidebar, l.sidebar_toggle.inset(6.0, 6.0), pal.text);
            painter.draw_icon(IconKind::Plus, l.new_session.inset(6.0, 6.0), pal.text);
            painter.draw_icon(IconKind::ChevronDown, l.shell_dropdown.inset(2.0, 8.0), pal.muted);
            let icons = [
                IconKind::Grid2,
                IconKind::Grid2Stacked,
                IconKind::Grid3,
                IconKind::Grid4,
            ];
            for (r, icon) in l.layout_buttons.iter().zip(icons) {
                painter.draw_icon(icon, r.inset(6.0, 6.0), pal.text);
            }
            painter.draw_icon(IconKind::Expand, l.expand.inset(6.0, 6.0), pal.text);
            if let Some(label) = self.model.blocked_label() {
                painter.fill_rounded_rect(l.blocked_capsule, 10.0, pal.blocked);
                self.text_font(
                    painter,
                    &label,
                    l.blocked_capsule,
                    pal.canvas,
                    UiFont::Semibold(UiFontSize::S12),
                    TextAlign::Center,
                );
            }
            painter.draw_icon(IconKind::Settings, l.settings.inset(6.0, 6.0), pal.text);
            painter.draw_icon(IconKind::Inspector, l.inspector_toggle.inset(6.0, 6.0), pal.text);
        }

        fn paint_banner(&mut self, painter: &mut D2DPainter, l: &ShellLayout) {
            let (Some(b), Some(dl), Some(x)) = (l.banner, l.banner_download, l.banner_dismiss)
            else {
                return;
            };
            let pal = self.palette;
            painter.fill_rect(b, pal.elevated);
            let version = self.model.update_version.clone().unwrap_or_default();
            self.text(
                painter,
                &format!("AtlasTerm {version} is available"),
                Rect::new(b.x + 10.0, b.y, b.width - 140.0, b.height),
                pal.text,
            );
            painter.fill_rounded_rect(dl, 4.0, pal.working);
            self.text_font(
                painter,
                "Download",
                dl,
                pal.canvas,
                UiFont::Semibold(UiFontSize::S12),
                TextAlign::Center,
            );
            painter.draw_icon(IconKind::Close, x.inset(3.0, 3.0), pal.muted);
        }

        fn paint_sidebar(&mut self, painter: &mut D2DPainter, l: &ShellLayout, now: u64) {
            let (Some(sidebar), Some(sections)) = (l.sidebar, l.sidebar_sections) else {
                return;
            };
            let pal = self.palette;
            painter.fill_rect(sidebar, pal.panel);
            painter.draw_line(
                Point::new(sidebar.right() - 0.5, sidebar.y),
                Point::new(sidebar.right() - 0.5, sidebar.bottom()),
                pal.border,
                1.0,
            );
            painter.push_clip(sections);
            let mut y = sections.y + 6.0;
            self.text_font(
                painter,
                "SECTIONS",
                Rect::new(sections.x + 10.0, y, sections.width - 20.0, 18.0),
                pal.muted,
                UiFont::Semibold(UiFontSize::S11),
                TextAlign::Leading,
            );
            y += 22.0;
            let session = self.session.session.clone();
            let focused = logic::focused_section(&session).map(|w| w.id.clone());
            for entry in &self.session.sidebar.clone() {
                match entry {
                    SidebarEntry::Section { section_id } => {
                        if let Some(ws) = session.workspaces.iter().find(|w| &w.id == section_id) {
                            y = self.paint_section_row(painter, sections, ws, y, 0.0, &focused, now);
                        }
                    }
                    SidebarEntry::RepoGroup {
                        repo_root,
                        name,
                        section_ids,
                    } => {
                        let row = Rect::new(sections.x, y, sections.width, ROW_H);
                        let collapsed = self.collapsed_groups.contains(repo_root);
                        painter.draw_icon(
                            if collapsed {
                                IconKind::ChevronRight
                            } else {
                                IconKind::ChevronDown
                            },
                            Rect::new(row.x + 6.0, row.y + 6.0, 12.0, 12.0),
                            pal.muted,
                        );
                        painter.draw_icon(
                            IconKind::Repo,
                            Rect::new(row.x + 22.0, row.y + 5.0, 14.0, 14.0),
                            pal.muted,
                        );
                        let states = section_ids
                            .iter()
                            .filter_map(|id| session.workspaces.iter().find(|w| &w.id == id))
                            .flat_map(logic::section_states);
                        self.dot(
                            painter,
                            Point::new(row.right() - 12.0, row.y + ROW_H / 2.0),
                            self.dot_color(logic::rollup(states)),
                        );
                        self.text_font(
                            painter,
                            name,
                            Rect::new(row.x + 42.0, row.y, row.width - 70.0, ROW_H),
                            pal.text,
                            UiFont::Semibold(UiFontSize::S12),
                            TextAlign::Leading,
                        );
                        self.hit(row, Target::RepoGroup(repo_root.clone()));
                        y += ROW_H;
                        if !collapsed {
                            for id in section_ids {
                                if let Some(ws) = session.workspaces.iter().find(|w| &w.id == id) {
                                    y = self.paint_section_row(
                                        painter, sections, ws, y, 14.0, &focused, now,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            painter.pop_clip();

            // Missing default folder footer.
            let launch = settings_commands::launch_state(&self.state);
            if launch.default_folder_missing {
                let footer = Rect::new(sections.x, sections.bottom() - 40.0, sections.width, 40.0);
                painter.fill_rect(footer, pal.elevated);
                painter.draw_icon(
                    IconKind::Warning,
                    Rect::new(footer.x + 8.0, footer.y + 12.0, 16.0, 16.0),
                    pal.blocked,
                );
                self.text(
                    painter,
                    "Default folder missing \u{00B7} Choose\u{2026}",
                    Rect::new(footer.x + 30.0, footer.y, footer.width - 36.0, footer.height),
                    pal.text,
                );
                self.hit(footer, Target::MissingFolder);
            }

            if let Some(recent) = l.sidebar_recent {
                painter.fill_rect(recent, pal.panel);
                painter.draw_line(
                    Point::new(recent.x, recent.y + 0.5),
                    Point::new(recent.right(), recent.y + 0.5),
                    pal.border,
                    1.0,
                );
                let mut y = recent.y + 6.0;
                self.text_font(
                    painter,
                    "RECENT",
                    Rect::new(recent.x + 10.0, y, recent.width - 20.0, 18.0),
                    pal.muted,
                    UiFont::Semibold(UiFontSize::S11),
                    TextAlign::Leading,
                );
                y += 22.0;
                painter.push_clip(recent);
                for record in self.recent.clone() {
                    let row = Rect::new(recent.x, y, recent.width, ROW_H);
                    let title = record
                        .title
                        .clone()
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| record.agent_kind.clone());
                    self.dot(
                        painter,
                        Point::new(row.x + 14.0, row.y + ROW_H / 2.0),
                        self.dot_color(Some(record.last_state)),
                    );
                    self.text(
                        painter,
                        &title,
                        Rect::new(row.x + 26.0, row.y, row.width - 34.0, ROW_H),
                        pal.text,
                    );
                    self.hit(row, Target::Recent(record.id.clone()));
                    y += ROW_H;
                }
                let all = Rect::new(recent.x, y, recent.width, ROW_H);
                self.text(
                    painter,
                    "Show all\u{2026}",
                    Rect::new(all.x + 14.0, all.y, all.width - 20.0, ROW_H),
                    pal.working,
                );
                self.hit(all, Target::RecentShowAll);
                painter.pop_clip();
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn paint_section_row(
            &mut self,
            painter: &mut D2DPainter,
            column: Rect,
            ws: &atlasterm_core::session::Workspace,
            y: f32,
            indent: f32,
            focused: &Option<String>,
            now: u64,
        ) -> f32 {
            let pal = self.palette;
            let row = Rect::new(column.x, y, column.width, ROW_H);
            if focused.as_deref() == Some(ws.id.as_str()) {
                painter.fill_rect(row, pal.elevated);
            }
            // Progressive tint fill while the 3 s hold is pending on this row.
            if self.model.rename.remaining_ms(now).is_some() {
                let progress = self.model.rename.progress(now);
                if progress > 0.0 && self.hold_target_is(&ws.id) {
                    painter.fill_rect_alpha(
                        Rect::new(row.x, row.y, row.width * progress, row.height),
                        pal.working,
                        0.25,
                    );
                }
            }
            let x = row.x + 8.0 + indent;
            self.dot(
                painter,
                Point::new(x + 4.0, row.y + ROW_H / 2.0),
                self.dot_color(logic::rollup(logic::section_states(ws))),
            );
            let glyph = if ws.is_worktree {
                IconKind::Worktree
            } else if ws.repo_root.is_some() {
                IconKind::Repo
            } else {
                IconKind::Folder
            };
            painter.draw_icon(glyph, Rect::new(x + 12.0, row.y + 5.0, 14.0, 14.0), pal.muted);
            let name_rect = Rect::new(x + 32.0, row.y, row.right() - x - 80.0, ROW_H);
            match &self.editing {
                Some(Editing {
                    kind: EditKind::Section(id),
                    input,
                }) if id == &ws.id => {
                    painter.fill_rect(name_rect.inset(0.0, 2.0), pal.canvas);
                    painter.stroke_rect(name_rect.inset(0.0, 2.0), pal.working);
                    self.text(painter, &format!("{}\u{258F}", input.text()), name_rect, pal.text);
                }
                _ => self.text(painter, &ws.name, name_rect, pal.text),
            }
            let blocked = logic::section_blocked(ws);
            let mut rx = row.right() - 8.0;
            let count = ws.tabs.len().to_string();
            self.text_font(
                painter,
                &count,
                Rect::new(rx - 20.0, row.y, 20.0, ROW_H),
                pal.muted,
                UiFont::Regular(UiFontSize::S11),
                TextAlign::Trailing,
            );
            rx -= 24.0;
            if blocked > 0 {
                let pill = Rect::new(rx - 30.0, row.y + 4.0, 30.0, ROW_H - 8.0);
                painter.fill_rounded_rect(pill, 8.0, pal.blocked);
                self.text_font(
                    painter,
                    &format!("\u{25CF} {blocked}"),
                    pill,
                    pal.canvas,
                    UiFont::Semibold(UiFontSize::S11),
                    TextAlign::Center,
                );
            }
            self.hit(row, Target::Section(ws.id.clone()));
            let mut y = y + ROW_H;
            if !ws.collapsed_in_sidebar {
                for tab in &ws.tabs {
                    let trow = Rect::new(column.x, y, column.width, ROW_H - 2.0);
                    if ws.selected_tab_id.as_deref() == Some(tab.id.as_str())
                        && focused.as_deref() == Some(ws.id.as_str())
                    {
                        painter.fill_rect_alpha(trow, pal.working, 0.12);
                    }
                    let states = tab
                        .layout
                        .panes()
                        .iter()
                        .filter_map(|p| p.agent.as_ref().map(|a| a.state))
                        .collect::<Vec<_>>();
                    self.dot(
                        painter,
                        Point::new(x + 20.0, trow.y + trow.height / 2.0),
                        self.dot_color(logic::rollup(states)),
                    );
                    painter.draw_icon(
                        if tab.grid_shape.is_some() {
                            IconKind::Grid4
                        } else {
                            IconKind::Terminal
                        },
                        Rect::new(x + 28.0, trow.y + 5.0, 12.0, 12.0),
                        pal.muted,
                    );
                    self.text(
                        painter,
                        &tab.display_title(),
                        Rect::new(x + 46.0, trow.y, trow.right() - x - 54.0, trow.height),
                        pal.text,
                    );
                    self.hit(
                        trow,
                        Target::SessionRow {
                            section: ws.id.clone(),
                            tab: tab.id.clone(),
                        },
                    );
                    y += ROW_H - 2.0;
                }
            }
            y
        }

        fn hold_target_is(&self, id: &str) -> bool {
            // The hold target is the section under the pointer when the press began.
            matches!(self.target_at(self.pointer), Some(Target::Section(ref s)) if s == id)
        }

        fn paint_tabbar(&mut self, painter: &mut D2DPainter, l: &ShellLayout) {
            let pal = self.palette;
            let bar = l.tab_bar;
            painter.fill_rect(bar, pal.panel);
            painter.draw_line(
                Point::new(bar.x, bar.bottom() - 0.5),
                Point::new(bar.right(), bar.bottom() - 0.5),
                pal.border,
                1.0,
            );
            let Some(ws) = logic::focused_section(&self.session.session).cloned() else {
                return;
            };
            let selected = ws
                .selected_tab_id
                .clone()
                .or_else(|| ws.tabs.first().map(|t| t.id.clone()));
            let mut x = bar.x;
            painter.push_clip(bar);
            for tab in &ws.tabs {
                let r = Rect::new(x, bar.y, TAB_W, bar.height);
                let is_sel = selected.as_deref() == Some(tab.id.as_str());
                painter.fill_rect(r, if is_sel { pal.canvas } else { pal.panel });
                painter.draw_line(
                    Point::new(r.right() - 0.5, r.y + 6.0),
                    Point::new(r.right() - 0.5, r.bottom() - 6.0),
                    pal.border,
                    1.0,
                );
                if is_sel {
                    painter.fill_rect(Rect::new(r.x, r.y, r.width, 2.0), pal.working);
                }
                let states = tab
                    .layout
                    .panes()
                    .iter()
                    .filter_map(|p| p.agent.as_ref().map(|a| a.state))
                    .collect::<Vec<_>>();
                self.dot(
                    painter,
                    Point::new(r.x + 12.0, r.y + r.height / 2.0),
                    self.dot_color(logic::rollup(states)),
                );
                let title_rect = Rect::new(r.x + 22.0, r.y, r.width - 46.0, r.height);
                match &self.editing {
                    Some(Editing {
                        kind: EditKind::Tab(id),
                        input,
                    }) if id == &tab.id => {
                        painter.fill_rect(title_rect.inset(0.0, 5.0), pal.canvas);
                        painter.stroke_rect(title_rect.inset(0.0, 5.0), pal.working);
                        self.text(painter, &format!("{}\u{258F}", input.text()), title_rect, pal.text);
                    }
                    _ => self.text(
                        painter,
                        &tab.display_title(),
                        title_rect,
                        if is_sel { pal.text } else { pal.muted },
                    ),
                }
                self.hit(r, Target::Tab(tab.id.clone()));
                let close = Rect::new(r.right() - 22.0, r.y + (r.height - 14.0) / 2.0, 14.0, 14.0);
                painter.draw_icon(IconKind::Close, close, pal.muted);
                self.hit(close, Target::TabClose(tab.id.clone()));
                x += TAB_W;
            }
            let add = Rect::new(x + 6.0, bar.y + (bar.height - 18.0) / 2.0, 18.0, 18.0);
            painter.draw_icon(IconKind::Plus, add, pal.muted);
            self.hit(add, Target::TabAdd);
            painter.pop_clip();
        }

        fn paint_content(&mut self, painter: &mut D2DPainter, l: &ShellLayout) {
            let pal = self.palette;
            let content = l.content;
            painter.fill_rect(content, pal.canvas);
            // First-run gates (EULA, default folder) are modal cards; no pane is laid out or
            // spawned until they resolve.
            if !self.launch_ready() {
                return;
            }
            let Some(ws) = logic::focused_section(&self.session.session).cloned() else {
                self.text_font(
                    painter,
                    "No sections \u{00B7} Ctrl+Shift+N",
                    content,
                    pal.muted,
                    UiFont::Regular(UiFontSize::S13),
                    TextAlign::Center,
                );
                return;
            };
            let Some(tab) = ws
                .selected_tab_id
                .as_deref()
                .and_then(|id| ws.tabs.iter().find(|t| t.id == id))
                .or_else(|| ws.tabs.first())
                .cloned()
            else {
                self.text_font(
                    painter,
                    "No sessions \u{00B7} Ctrl+Shift+T",
                    content,
                    pal.muted,
                    UiFont::Regular(UiFontSize::S13),
                    TextAlign::Center,
                );
                return;
            };
            let area = content.inset(GRID_GAP, GRID_GAP);
            let (leaves, dividers) = match tab.zoomed_pane_id.as_deref() {
                Some(zoomed) if tab.layout.panes().iter().any(|p| p.id == zoomed) => (
                    vec![crate::shell_layout::LeafRect {
                        id: zoomed.to_string(),
                        is_empty: false,
                        rect: area,
                    }],
                    Vec::new(),
                ),
                _ => layout_split_tree(&tab.layout, area, GRID_GAP),
            };
            let total = leaves.len();
            let metrics = painter.metrics();
            let focused = tab.focused_pane_id.clone();
            for (slot, leaf) in leaves.iter().enumerate() {
                if leaf.is_empty {
                    painter.stroke_dashed_rect(leaf.rect.inset(0.5, 0.5), pal.border);
                    let c = leaf.rect.center();
                    self.text_font(
                        painter,
                        &format!("Slot {}", slot + 1),
                        Rect::new(leaf.rect.x, c.y - 46.0, leaf.rect.width, 20.0),
                        pal.muted,
                        UiFont::Semibold(UiFontSize::S13),
                        TextAlign::Center,
                    );
                    let labels = ["Open session", "New session\u{2026}", "Past session\u{2026}"];
                    for (i, label) in labels.iter().enumerate() {
                        let b = Rect::new(c.x - 70.0, c.y - 16.0 + i as f32 * 28.0, 140.0, 24.0);
                        painter.fill_rounded_rect(b, 4.0, pal.elevated);
                        self.text_font(
                            painter,
                            label,
                            b,
                            pal.text,
                            UiFont::Regular(UiFontSize::S12),
                            TextAlign::Center,
                        );
                        let t = match i {
                            0 => Target::SlotOpen {
                                tab: tab.id.clone(),
                                slot,
                            },
                            1 => Target::SlotNew {
                                tab: tab.id.clone(),
                                slot,
                            },
                            _ => Target::SlotPast {
                                section: ws.id.clone(),
                                tab: tab.id.clone(),
                                slot,
                            },
                        };
                        self.hit(b, t);
                    }
                    continue;
                }
                let Some(pane) = tab.layout.panes().into_iter().find(|p| p.id == leaf.id).cloned()
                else {
                    continue;
                };
                let (header, body) = pane_header_split(leaf.rect);
                painter.fill_rect(header, pal.panel);
                let label = if tab.grid_shape.is_some() {
                    slot_header_label(&pane.display_title(), slot, total)
                } else {
                    pane.display_title()
                };
                self.text(
                    painter,
                    &label,
                    Rect::new(header.x + 8.0, header.y, header.width - 100.0, header.height),
                    pal.text,
                );
                if tab.grid_shape.is_some() {
                    let mv = Rect::new(header.right() - 88.0, header.y + 2.0, 84.0, header.height - 4.0);
                    self.text_font(
                        painter,
                        "Move to tab",
                        mv,
                        pal.working,
                        UiFont::Regular(UiFontSize::S11),
                        TextAlign::Trailing,
                    );
                    self.hit(
                        mv,
                        Target::MoveToTab {
                            tab: tab.id.clone(),
                            slot,
                        },
                    );
                }
                let (cols, rows) = logic::grid_size(
                    body.width,
                    body.height,
                    metrics.cell_width,
                    metrics.cell_height,
                );
                self.ensure_pane(&pane, cols, rows);
                let is_focused = focused.as_deref() == Some(pane.id.as_str());
                let term_rect = body.inset(4.0, 2.0);
                match self.state.panes.get(&pane.id) {
                    Ok(host) => {
                        let snap = host.surface_snapshot(&self.theme);
                        if is_focused && snap.cursor.visible && snap.scrollback_offset == 0 {
                            self.ime_caret = Some(ImeCaret {
                                origin_dip: (term_rect.x, term_rect.y),
                                cell_dip: (metrics.cell_width, metrics.cell_height),
                                cursor: (usize::from(snap.cursor.row), usize::from(snap.cursor.col)),
                            });
                        }
                        let frame = snapshot_to_frame(&snap, &self.theme, is_focused);
                        painter.fill_rect(body, self.theme.background);
                        paint_terminal(painter, term_rect, &frame);
                    }
                    Err(_) => {
                        painter.fill_rect(body, self.theme.background);
                        self.text_font(
                            painter,
                            "Starting\u{2026}",
                            body,
                            pal.muted,
                            UiFont::Regular(UiFontSize::S12),
                            TextAlign::Center,
                        );
                    }
                }
                self.hit(leaf.rect, Target::Pane(pane.id.clone()));
                painter.stroke_rect(
                    leaf.rect.inset(0.5, 0.5),
                    if is_focused { pal.working } else { pal.border },
                );
            }
            for d in dividers {
                self.hit(d.rect.inset(-2.0, -2.0), Target::Divider(d));
            }
        }

        fn section_header(
            &mut self,
            painter: &mut D2DPainter,
            col: Rect,
            y: f32,
            name: &'static str,
        ) -> (f32, bool) {
            let pal = self.palette;
            let row = Rect::new(col.x, y, col.width, INSPECTOR_ROW_H);
            let collapsed = self.collapsed_inspector.contains(name);
            painter.draw_icon(
                if collapsed {
                    IconKind::ChevronRight
                } else {
                    IconKind::ChevronDown
                },
                Rect::new(row.x + 8.0, row.y + 6.0, 10.0, 10.0),
                pal.muted,
            );
            self.text_font(
                painter,
                name,
                Rect::new(row.x + 22.0, row.y, row.width - 30.0, row.height),
                pal.muted,
                UiFont::Semibold(UiFontSize::S11),
                TextAlign::Leading,
            );
            self.hit(row, Target::InspectorSection(name));
            (y + INSPECTOR_ROW_H, !collapsed)
        }

        fn kv(&self, painter: &mut D2DPainter, col: Rect, y: f32, k: &str, v: &str) -> f32 {
            let pal = self.palette;
            self.text(painter, k, Rect::new(col.x + 22.0, y, 80.0, INSPECTOR_ROW_H), pal.muted);
            self.text(
                painter,
                v,
                Rect::new(col.x + 104.0, y, col.width - 112.0, INSPECTOR_ROW_H),
                pal.text,
            );
            y + INSPECTOR_ROW_H
        }

        fn paint_inspector(&mut self, painter: &mut D2DPainter, l: &ShellLayout) {
            let Some(col) = l.inspector else {
                return;
            };
            let pal = self.palette;
            painter.fill_rect(col, pal.panel);
            painter.draw_line(
                Point::new(col.x + 0.5, col.y),
                Point::new(col.x + 0.5, col.bottom()),
                pal.border,
                1.0,
            );
            // Segmented Info / Commands control.
            let seg = Rect::new(col.x + 12.0, col.y + 8.0, col.width - 24.0, 24.0);
            painter.fill_rounded_rect(seg, 4.0, pal.elevated);
            for (i, (label, tab)) in [("Info", InspectorTab::Info), ("Commands", InspectorTab::Commands)]
                .into_iter()
                .enumerate()
            {
                let r = Rect::new(seg.x + i as f32 * seg.width / 2.0, seg.y, seg.width / 2.0, seg.height);
                if self.model.inspector_tab == tab {
                    painter.fill_rounded_rect(r.inset(2.0, 2.0), 3.0, pal.canvas);
                }
                self.text_font(painter, label, r, pal.text, UiFont::Regular(UiFontSize::S12), TextAlign::Center);
                self.hit(r, Target::InspectorTab(tab));
            }
            let body = Rect::from_ltrb(col.x, seg.bottom() + 8.0, col.right(), col.bottom());
            painter.push_clip(body);
            match self.model.inspector_tab {
                InspectorTab::Info => self.paint_info(painter, body),
                InspectorTab::Commands => self.paint_commands(painter, body),
            }
            painter.pop_clip();
        }

        fn paint_info(&mut self, painter: &mut D2DPainter, col: Rect) {
            let pal = self.palette;
            let mut y = col.y;
            let pane_id = self.focused_pane_id();
            let (ny, open) = self.section_header(painter, col, y, "AGENT");
            y = ny;
            if open {
                match pane_id.as_deref().and_then(|p| self.state.monitor.explain(p)) {
                    Some(ex) => {
                        let since = self
                            .session
                            .session
                            .find_pane(pane_id.as_deref().unwrap_or_default())
                            .and_then(|p| p.agent.as_ref().map(|a| a.since_epoch_ms))
                            .unwrap_or(0);
                        let now_epoch = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                        let elapsed = now_epoch.saturating_sub(since) / 1000;
                        y = self.kv(painter, col, y, "Kind", &ex.display_name);
                        y = self.kv(painter, col, y, "State", &format!("{:?}", ex.state));
                        y = self.kv(painter, col, y, "Reason", &ex.reason);
                        y = self.kv(painter, col, y, "Match", &ex.match_rule);
                        y = self.kv(painter, col, y, "Elapsed", &format!("{}m {}s", elapsed / 60, elapsed % 60));
                        y = self.kv(painter, col, y, "PID", &ex.pid.to_string());
                        y = self.kv(painter, col, y, "Command", &ex.command_line);
                    }
                    None => {
                        y = self.kv(painter, col, y, "Agent", "None detected");
                    }
                }
            }
            let (ny, open) = self.section_header(painter, col, y + 6.0, "SECTION");
            y = ny;
            if open {
                if let Some(ws) = logic::focused_section(&self.session.session).cloned() {
                    y = self.kv(painter, col, y, "Name", &ws.name);
                    y = self.kv(painter, col, y, "Folder", &ws.root);
                    match self.git.get(&ws.root).cloned().flatten() {
                        Some(g) => {
                            y = self.kv(painter, col, y, "Branch", &g.branch);
                            y = self.kv(
                                painter,
                                col,
                                y,
                                "Status",
                                &format!("\u{2191}{} \u{2193}{} \u{00B7} {} dirty", g.ahead, g.behind, g.dirty_count),
                            );
                        }
                        None => {
                            if let Some(branch) = ws.branch.as_deref() {
                                y = self.kv(painter, col, y, "Branch", branch);
                            }
                        }
                    }
                    if let Some(b) = ws.worktree_bootstrap.as_ref() {
                        y = self.kv(
                            painter,
                            col,
                            y,
                            "Bootstrap",
                            &format!("{} copied \u{00B7} {} linked \u{00B7} {} skipped", b.copied, b.linked.len(), b.skipped),
                        );
                    }
                }
            }
            let (ny, open) = self.section_header(painter, col, y + 6.0, "HISTORY");
            y = ny;
            if open {
                match pane_id
                    .clone()
                    .and_then(|p| registry_commands::registry_pane_session(&self.state, p))
                {
                    Some(rec) => {
                        y = self.kv(painter, col, y, "Ref", &short(rec.session_ref.as_deref().unwrap_or(&rec.id), 12));
                        y = self.kv(painter, col, y, "Resumed", &rec.times_resumed.to_string());
                        let r = Rect::new(col.x + 22.0, y, 140.0, INSPECTOR_ROW_H);
                        self.text(painter, "Show in Sessions", r, pal.working);
                        self.hit(r, Target::Action("history"));
                        y += INSPECTOR_ROW_H;
                    }
                    None => y = self.kv(painter, col, y, "Session", "Not recorded"),
                }
            }
            let (ny, open) = self.section_header(painter, col, y + 6.0, "ACTIONS");
            y = ny;
            if open {
                let count = pane_id
                    .as_deref()
                    .and_then(|p| self.state.monitor.stop_targets(p))
                    .map(|t| t.all.len())
                    .unwrap_or(0);
                let actions: [(&str, &'static str); 7] = [
                    ("Focus", "focus"),
                    ("Send Enter", "enter"),
                    ("Send y", "y"),
                    ("Stop Process \u{25B8}", "stop"),
                    ("Resume", "resume"),
                    ("Remove Worktree\u{2026}", "remove-worktree"),
                    ("", ""),
                ];
                for (label, id) in actions.iter().filter(|(l, _)| !l.is_empty()) {
                    let label = if *id == "stop" {
                        atlasterm_win::menus::stop_process_label(count)
                    } else {
                        label.to_string()
                    };
                    let r = Rect::new(col.x + 14.0, y + 2.0, col.width - 28.0, INSPECTOR_ROW_H);
                    painter.fill_rounded_rect(r, 4.0, pal.elevated);
                    self.text(painter, &label, Rect::new(r.x + 8.0, r.y, r.width - 16.0, r.height), pal.text);
                    self.hit(r, Target::Action(id));
                    y += INSPECTOR_ROW_H + 4.0;
                }
            }
        }

        fn paint_commands(&mut self, painter: &mut D2DPainter, col: Rect) {
            let pal = self.palette;
            let mut y = col.y;
            // SAVED
            let (ny, open) = self.section_header(painter, col, y, "SAVED");
            let chip = Rect::new(col.right() - 64.0, y + 3.0, 24.0, INSPECTOR_ROW_H - 6.0);
            painter.fill_rounded_rect(chip, 7.0, pal.elevated);
            self.text_font(
                painter,
                &self.inspector.saved.len().to_string(),
                chip,
                pal.muted,
                UiFont::Regular(UiFontSize::S11),
                TextAlign::Center,
            );
            let add = Rect::new(col.right() - 30.0, y + 4.0, 14.0, 14.0);
            painter.draw_icon(IconKind::Plus, add, pal.muted);
            self.hit(add, Target::SavedAdd);
            y = ny;
            if open {
                for (i, saved) in self.inspector.saved.clone().iter().enumerate() {
                    let r = Rect::new(col.x + 10.0, y, col.width - 20.0, INSPECTOR_ROW_H);
                    if self.inspector.focused_saved == Some(i) {
                        painter.fill_rect(r, pal.elevated);
                    }
                    painter.draw_icon(IconKind::Play, Rect::new(r.x + 4.0, r.y + 6.0, 10.0, 10.0), pal.done);
                    self.text(painter, &saved.name, Rect::new(r.x + 20.0, r.y, r.width - 44.0, r.height), pal.text);
                    self.hit(r, Target::SavedRow(i));
                    let rm = Rect::new(r.right() - 18.0, r.y + 4.0, 14.0, 14.0);
                    painter.draw_icon(IconKind::BookmarkFilled, rm, pal.working);
                    self.hit(rm, Target::SavedRemove(i));
                    y += INSPECTOR_ROW_H;
                }
            }
            // RECENT IN THIS SESSION
            let (ny, open) = self.section_header(painter, col, y + 6.0, "RECENT IN THIS SESSION");
            y = ny;
            if open {
                let recent = self
                    .inspector
                    .commands
                    .as_ref()
                    .map(|c| c.recent_unique.clone())
                    .unwrap_or_default();
                for (i, cmd) in recent.iter().take(20).enumerate() {
                    let r = Rect::new(col.x + 10.0, y, col.width - 20.0, INSPECTOR_ROW_H);
                    self.text_font(painter, &cmd.command, Rect::new(r.x + 6.0, r.y, r.width - 30.0, r.height), pal.text, UiFont::Mono(UiFontSize::S12), TextAlign::Leading);
                    self.hit(r, Target::RecentCmd(i));
                    let saved = self.inspector.saved.iter().any(|s| s.text == cmd.command);
                    let bm = Rect::new(r.right() - 18.0, r.y + 4.0, 14.0, 14.0);
                    painter.draw_icon(
                        if saved { IconKind::BookmarkFilled } else { IconKind::BookmarkOutline },
                        bm,
                        pal.muted,
                    );
                    self.hit(bm, Target::RecentCmdBookmark(i));
                    y += INSPECTOR_ROW_H;
                }
            }
            // HISTORY
            let (ny, open) = self.section_header(painter, col, y + 6.0, "HISTORY");
            y = ny;
            if open {
                for (i, ranked) in self.inspector.ranked.clone().iter().enumerate() {
                    let r = Rect::new(col.x + 10.0, y, col.width - 20.0, INSPECTOR_ROW_H);
                    self.text_font(painter, &ranked.command, Rect::new(r.x + 6.0, r.y, r.width - 64.0, r.height), pal.text, UiFont::Mono(UiFontSize::S12), TextAlign::Leading);
                    self.text_font(painter, &format!("\u{00D7}{}", ranked.count), Rect::new(r.right() - 58.0, r.y, 32.0, r.height), pal.muted, UiFont::Regular(UiFontSize::S11), TextAlign::Trailing);
                    self.hit(r, Target::HistoryRow(i));
                    let saved = self.inspector.saved.iter().any(|s| s.text == ranked.command);
                    let star = Rect::new(r.right() - 20.0, r.y, 18.0, r.height);
                    self.text_font(painter, if saved { "\u{2605}" } else { "\u{2606}" }, star, pal.blocked, UiFont::Regular(UiFontSize::S12), TextAlign::Center);
                    self.hit(star, Target::HistoryStar(i));
                    y += INSPECTOR_ROW_H;
                    if self.inspector.history_expanded == Some(i) {
                        let output = ranked.last_run.output.clone().unwrap_or_else(|| "(no captured output)".into());
                        for line in output.lines().take(12) {
                            self.text_font(painter, line, Rect::new(col.x + 20.0, y, col.width - 30.0, 18.0), pal.muted, UiFont::Mono(UiFontSize::S11), TextAlign::Leading);
                            y += 18.0;
                        }
                    }
                }
                let all = Rect::new(col.x + 16.0, y + 2.0, 80.0, INSPECTOR_ROW_H);
                self.text(painter, "Show all", all, pal.working);
                self.hit(all, Target::RecentShowAll);
            }
        }

        fn paint_status(&mut self, painter: &mut D2DPainter, l: &ShellLayout, now: u64) {
            let pal = self.palette;
            let bar = l.status_bar;
            painter.fill_rect(bar, pal.panel);
            painter.draw_line(Point::new(bar.x, bar.y + 0.5), Point::new(bar.right(), bar.y + 0.5), pal.border, 1.0);
            let left = match logic::focused_section(&self.session.session) {
                Some(ws) => {
                    let cwd = self
                        .focused_pane_id()
                        .and_then(|p| self.session.session.find_pane(&p).map(|p| p.cwd.clone()))
                        .unwrap_or_else(|| ws.root.clone());
                    format!("{} \u{00B7} {}", ws.name, cwd)
                }
                None => String::new(),
            };
            self.text_font(painter, &left, Rect::new(bar.x + 10.0, bar.y, bar.width * 0.5, bar.height), pal.muted, UiFont::Regular(UiFontSize::S11), TextAlign::Leading);
            let right_rect = Rect::new(bar.x + bar.width * 0.5, bar.y, bar.width * 0.5 - 10.0, bar.height);
            if let Some((pane, count)) = self.force_kill_confirm.clone() {
                let _ = pane;
                self.text_font(painter, &format!("Force kill {count} processes?"), Rect::new(right_rect.x, bar.y, right_rect.width - 110.0, bar.height), pal.blocked, UiFont::Semibold(UiFontSize::S11), TextAlign::Trailing);
                let yes = Rect::new(bar.right() - 104.0, bar.y + 3.0, 48.0, bar.height - 6.0);
                let no = Rect::new(bar.right() - 52.0, bar.y + 3.0, 44.0, bar.height - 6.0);
                painter.fill_rounded_rect(yes, 3.0, pal.blocked);
                self.text_font(painter, "Kill", yes, pal.canvas, UiFont::Semibold(UiFontSize::S11), TextAlign::Center);
                painter.fill_rounded_rect(no, 3.0, pal.elevated);
                self.text_font(painter, "Cancel", no, pal.text, UiFont::Regular(UiFontSize::S11), TextAlign::Center);
                self.hit(yes, Target::ForceKill(true));
                self.hit(no, Target::ForceKill(false));
            } else if let Some(stop) = &self.stop {
                let label = logic::stop_countdown_label(&stop.leader, stop.deadline_ms.saturating_sub(now));
                self.text_font(painter, &label, right_rect, pal.blocked, UiFont::Regular(UiFontSize::S11), TextAlign::Trailing);
            } else if let Some((text, _)) = &self.notice {
                self.text_font(painter, text, right_rect, pal.text, UiFont::Regular(UiFontSize::S11), TextAlign::Trailing);
            }
        }

        fn paint_toasts(&mut self, painter: &mut D2DPainter, l: &ShellLayout) {
            let pal = self.palette;
            let toasts = self.model.toasts.toasts().to_vec();
            for (toast, r) in toasts.iter().zip(toast_rects(l.content, toasts.len())) {
                painter.fill_rounded_rect(r, 6.0, pal.elevated);
                painter.stroke_rect(r, pal.border);
                self.text_font(painter, &toast.title, Rect::new(r.x + 12.0, r.y + 8.0, r.width - 24.0, 20.0), pal.text, UiFont::Semibold(UiFontSize::S12), TextAlign::Leading);
                self.text(painter, &toast.body, Rect::new(r.x + 12.0, r.y + 32.0, r.width - 24.0, 20.0), pal.muted);
                self.hit(r, Target::Toast(toast.id));
            }
        }

        fn tick(&mut self, ctx: &WindowContext) {
            let now = self.now_ms();
            if self.notice.as_ref().is_some_and(|(_, until)| *until <= now) {
                self.notice = None;
            }
            if self.undo.as_ref().is_some_and(|(_, until)| *until <= now) {
                self.undo = None;
            }
            if let Some(stop) = &self.stop {
                if stop.deadline_ms <= now {
                    let still = self.state.monitor.stop_targets(&stop.pane_id).is_some();
                    self.stop = None;
                    if still {
                        self.set_notice("Process still running \u{00B7} Stop Process \u{25B8} Force Kill");
                    }
                }
            }
            let _ = ctx;
        }
    }

    impl WindowHandler for ShellWindow {
        fn on_event(&mut self, ctx: &WindowContext, event: WindowEvent) -> bool {
            if self.hwnd.get() == 0 {
                self.hwnd.set(ctx.hwnd());
            }
            self.dpi = ctx.dpi();
            match event {
                WindowEvent::Resized { width, height } => {
                    self.width = width;
                    self.height = height;
                    ctx.set_timer(TIMER_TICK, 1000);
                    true
                }
                WindowEvent::Wake => {
                    self.handle_wake(ctx);
                    true
                }
                WindowEvent::Timer(TIMER_HOLD) => {
                    let now = self.now_ms();
                    if let Some(id) = self.model.rename.poll(now) {
                        ctx.kill_timer(TIMER_HOLD);
                        self.begin_edit(EditKind::Section(id));
                    } else if self.model.rename.remaining_ms(now).is_none() {
                        ctx.kill_timer(TIMER_HOLD);
                    }
                    true
                }
                WindowEvent::Timer(TIMER_TOASTS) => {
                    ctx.kill_timer(TIMER_TOASTS);
                    let changed = self.model.toasts.expire(self.now_ms());
                    self.arm_toast_timer(ctx);
                    changed
                }
                WindowEvent::Timer(_) => {
                    self.tick(ctx);
                    self.stop.is_some() || self.notice.is_some()
                }
                // While a modal card is up it owns all mouse input (focus trap).
                WindowEvent::MouseDown {
                    button: MouseButton::Left,
                    point,
                    ..
                } if self.modals.is_open() => {
                    let effect = self.modals.click(point, self.width, self.height);
                    self.run_modal_effect(effect);
                    true
                }
                WindowEvent::MouseDown { .. } | WindowEvent::Wheel { .. }
                    if self.modals.is_open() =>
                {
                    if let WindowEvent::Wheel { delta, .. } = event {
                        let effect = self.modals.wheel(delta);
                        self.run_modal_effect(effect);
                    }
                    true
                }
                WindowEvent::MouseDown {
                    button: MouseButton::Left,
                    point,
                    double,
                    modifiers,
                } => {
                    self.mouse_down(ctx, point, double, modifiers);
                    true
                }
                WindowEvent::MouseDown {
                    button: MouseButton::Right,
                    point,
                    ..
                } => {
                    self.right_click(ctx, point);
                    true
                }
                WindowEvent::MouseDown { .. } => false,
                WindowEvent::MouseMove { point, .. } => self.mouse_move(point),
                WindowEvent::MouseUp {
                    button: MouseButton::Left,
                    point,
                    ..
                } => {
                    let dragging = self.drag.is_some();
                    self.mouse_up(ctx, point);
                    self.drag = None;
                    let _ = dragging;
                    true
                }
                WindowEvent::MouseUp { .. } | WindowEvent::MouseLeave => false,
                WindowEvent::Wheel { delta, point, .. } => {
                    if let Some(Target::Pane(id)) = self.target_at(point) {
                        if let Ok(host) = self.state.panes.get(&id) {
                            host.scroll_viewport((delta * 3.0).round() as isize);
                            return true;
                        }
                    }
                    false
                }
                WindowEvent::KeyDown { vk, modifiers, .. } => {
                    self.key_down(vk, modifiers);
                    true
                }
                WindowEvent::Char(ch) => self.char_input(ch),
                WindowEvent::ImeCommit(text) => {
                    // Modals and inline edits take the text char by char; a pane gets it whole.
                    if self.modals.is_open() || self.editing.is_some() {
                        let mut repaint = false;
                        for ch in text.chars() {
                            repaint |= self.char_input(ch);
                        }
                        repaint
                    } else {
                        self.write_focused(text.as_bytes());
                        false
                    }
                }
                WindowEvent::MoveSizeEnd => {
                    self.save_placement();
                    false
                }
                WindowEvent::DroppedFiles(paths) => {
                    // An Explorer folder drop pre-fills New Section… (folder + basename).
                    if !self.modals.is_open() {
                        if let Some(path) = paths.iter().find(|p| p.is_dir()) {
                            self.open_new_section(Some(path.display().to_string()));
                        }
                    }
                    true
                }
                WindowEvent::Command(id) => {
                    let mut chosen = None;
                    dispatch_menu_id(id, |cmd| chosen = Some(cmd));
                    match chosen {
                        // The license gate's only way out is Quit (no close-to-tray, no spawns).
                        Some(MenuCommand::Exit) if self.modals.is_license_gate() => {
                            self.quitting = true;
                            atlasterm_win::shell_ui::post_quit(0);
                        }
                        Some(_) if self.modals.is_open() => {}
                        Some(cmd) => {
                            self.context = None;
                            self.menu_command(cmd);
                        }
                        None => {}
                    }
                    true
                }
                WindowEvent::App { msg, lparam, .. } if msg == WM_ATLAS_TRAY => {
                    self.tray_event(lparam);
                    true
                }
                WindowEvent::App { .. } => false,
                WindowEvent::ThemeChanged { .. } => {
                    let (palette, theme) = themes_for(self.state.config.load().appearance);
                    self.palette = palette;
                    self.theme = theme;
                    true
                }
                WindowEvent::DpiChanged { .. } | WindowEvent::Focus(_) => true,
            }
        }

        fn paint(&mut self, painter: &mut D2DPainter) {
            self.hits.clear();
            self.ime_caret = None;
            // Settings ▸ Font size applies live: rebuild the DirectWrite cell metrics once.
            let font = self.state.config.load().font_size;
            if font != self.terminal_font && painter.set_terminal_font_size(f32::from(font)).is_ok() {
                self.terminal_font = font;
            }
            let now = self.now_ms();
            let l = self.layout();
            self.paint_content(painter, &l);
            self.paint_sidebar(painter, &l, now);
            self.paint_banner(painter, &l);
            self.paint_tabbar(painter, &l);
            self.paint_inspector(painter, &l);
            self.paint_status(painter, &l, now);
            self.paint_toolbar(painter, &l);
            self.paint_toasts(painter, &l);
            self.modals.paint(painter, &self.palette, self.width, self.height);
            self.state.ack_rendered_output();
        }

        fn cursor_at(&self, point: Point) -> CursorShape {
            match self.layout().hit_test(point) {
                Some(ShellHit::SidebarResizer) | Some(ShellHit::InspectorResizer) => {
                    CursorShape::ResizeHorizontal
                }
                Some(ShellHit::RecentResizer) => CursorShape::ResizeVertical,
                _ => match self.target_at(point) {
                    Some(Target::Divider(d)) => match d.axis {
                        Axis::Horizontal => CursorShape::ResizeHorizontal,
                        Axis::Vertical => CursorShape::ResizeVertical,
                    },
                    Some(Target::Pane(_)) => CursorShape::IBeam,
                    _ => CursorShape::Arrow,
                },
            }
        }

        fn clear_color(&self) -> Rgb {
            self.palette.canvas
        }

        fn ime_caret(&self) -> Option<ImeCaret> {
            if self.modals.is_open() || self.editing.is_some() {
                return None;
            }
            self.ime_caret
        }

        fn can_close(&mut self) -> bool {
            self.save_placement();
            match logic::close_decision(self.quitting, &self.state.config.load()) {
                logic::CloseDecision::HideToTray => {
                    hide_window(self.hwnd());
                    false
                }
                logic::CloseDecision::Close => {
                    self.close_aux_windows();
                    true
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn snapshot_to_frame_maps_rows_cursor_and_inverse() {
            let theme = TerminalTheme::atlas_dark();
            let mut snap = TerminalSurfaceSnapshot::blank(2, 3, &theme);
            snap.cells[1].text = "x".into();
            snap.cells[1].attrs.insert(CellAttrs::INVERSE);
            snap.cursor.row = 1;
            snap.cursor.col = 2;
            let frame = snapshot_to_frame(&snap, &theme, true);
            assert_eq!(frame.rows.len(), 2);
            assert_eq!(frame.rows[0].len(), 3);
            assert_eq!(frame.rows[0][1].ch, 'x');
            assert_eq!(frame.rows[0][1].fg, theme.background);
            assert_eq!(frame.cursor, Some((1, 2)));
            assert!(frame.scrollback.is_none());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::logic::*;
    use atlasterm_core::agents::AgentState;
    use atlasterm_core::config::AppConfig;
    use atlasterm_core::notify::{build_tray_menu, TrayCommand, TrayEntry};
    use atlasterm_core::session::Session;
    use atlasterm_win::tray::{tray_command_close_action, CloseAction};

    #[test]
    fn rollup_prefers_blocked_then_working() {
        assert_eq!(
            rollup([AgentState::Done, AgentState::Blocked, AgentState::Working]),
            Some(AgentState::Blocked)
        );
        assert_eq!(
            rollup([AgentState::Idle, AgentState::Working]),
            Some(AgentState::Working)
        );
        assert_eq!(rollup([AgentState::Unknown]), None);
    }

    #[test]
    fn grid_size_fits_cells_with_minimums() {
        assert_eq!(grid_size(808.0, 404.0, 8.0, 20.0), (100, 20));
        assert_eq!(grid_size(0.0, 0.0, 8.0, 20.0), (2, 1));
        assert_eq!(grid_size(100.0, 100.0, 0.0, 0.0), (80, 24));
    }

    #[test]
    fn stop_countdown_and_force_kill_threshold() {
        assert_eq!(stop_countdown_label("node", 9_001), "Stopping node \u{00B7} 10s");
        assert!(!force_kill_needs_confirmation(3));
        assert!(force_kill_needs_confirmation(4));
    }

    fn config(keep_running_in_tray: bool) -> AppConfig {
        AppConfig {
            keep_running_in_tray,
            ..AppConfig::default()
        }
    }

    #[test]
    fn close_hides_to_tray_when_keep_running_in_tray() {
        assert_eq!(close_decision(false, &config(true)), CloseDecision::HideToTray);
    }

    #[test]
    fn close_shuts_down_without_keep_running_in_tray() {
        assert_eq!(close_decision(false, &config(false)), CloseDecision::Close);
        assert_eq!(close_decision(false, &AppConfig::default()), CloseDecision::Close);
    }

    #[test]
    fn quitting_bypasses_keep_running_in_tray() {
        assert_eq!(close_decision(true, &config(true)), CloseDecision::Close);
        assert_eq!(close_decision(true, &config(false)), CloseDecision::Close);
    }

    #[test]
    fn tray_quit_row_leads_to_shutdown_even_with_keep_running_in_tray() {
        let session: Session = serde_json::from_str("{}").expect("empty session");
        let entries = build_tray_menu(&session);
        let quit_id = entries
            .iter()
            .find_map(|e| match e {
                TrayEntry::Action { id, label, .. } if label == "Quit AtlasTerm" => Some(id.clone()),
                _ => None,
            })
            .expect("tray menu has a Quit AtlasTerm row");
        let cmd = TrayCommand::from_menu_id(&quit_id).expect("Quit row maps to a command");
        assert_eq!(cmd, TrayCommand::Quit);
        assert_eq!(tray_command_close_action(&cmd), Some(CloseAction::Shutdown));
        assert_eq!(tray_command_close_action(&TrayCommand::Open), None);
        // `quit()` sets `quitting`, so the follow-up WM_CLOSE closes instead of hiding.
        assert_eq!(close_decision(true, &config(true)), CloseDecision::Close);
    }
}
