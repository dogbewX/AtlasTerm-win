//! Native Win32 + Direct2D Sessions window (`Ctrl+Alt+H`, spec 10 §2).
//!
//! One instance, 960x540 DIPs, titled `AtlasTerm — Sessions`, raised if already open. It runs
//! on its own window class on `atlasterm-win`'s `d2d_window` host (Per-Monitor DPI, blocking
//! message loop, so 0% CPU while idle) and releases its state on `WM_DESTROY`.
//!
//! All filter, sort, pick-mode and Commands-tab rules live in
//! `atlasterm_core::sessions_view`; this module loads rows from the registry, paints the
//! toolbar / table / detail pane and forwards input. Actions go straight to in-process services
//! (`registry_commands`, `SessionManager`); actions that target the main window's focused pane
//! (Insert at Prompt, Run Again, Run in New Tab, Save as Command…) are sent to it as a
//! `sessions-command-action` event through the `NativeUiSink`.

use atlasterm_core::sessions_view::{Column, CommandColumn, CommandMenuItem};
use atlasterm_core::theme::AppearanceMode;
use atlasterm_core::ui_kit::UiPalette;

/// Window class registered for the Sessions window.
pub const CLASS_NAME: &str = "AtlasTermSessionsWindow";

// Spec 10 §2: the Sessions window opens at 960x540 DIPs (size owned by `sessions_view`).
const _: () = assert!(
    atlasterm_core::sessions_view::WINDOW_WIDTH == 960
        && atlasterm_core::sessions_view::WINDOW_HEIGHT == 540
);

/// Event the main window receives for Commands-tab actions.
pub const COMMAND_ACTION_EVENT: &str = "sessions-command-action";

/// Chrome palette for an appearance preference.
pub fn ui_palette(mode: AppearanceMode, system_dark: bool) -> UiPalette {
    let dark = match mode {
        AppearanceMode::Dark => true,
        AppearanceMode::Light => false,
        AppearanceMode::System => system_dark,
    };
    if dark {
        UiPalette::atlas_dark()
    } else {
        UiPalette::atlas_light()
    }
}

/// Fixed column widths in DIPs; `Title` takes the remaining width (at least 120).
pub fn column_widths(columns: &[Column], total: f32) -> Vec<f32> {
    let fixed = |c: Column| match c {
        Column::Agent => 96.0,
        Column::Title => 0.0,
        Column::Workspace => 130.0,
        Column::Branch => 110.0,
        Column::Started => 84.0,
        Column::LastActive => 84.0,
        Column::State => 72.0,
        Column::Resumable => 76.0,
        Column::Panel => 90.0,
    };
    let used: f32 = columns.iter().map(|c| fixed(*c)).sum();
    columns
        .iter()
        .map(|c| match c {
            Column::Title => (total - used).max(120.0),
            other => fixed(*other),
        })
        .collect()
}

/// Commands-tab column widths; `Command` takes the remaining width.
pub fn command_column_widths(total: f32) -> Vec<f32> {
    let fixed = |c: CommandColumn| match c {
        CommandColumn::Time => 84.0,
        CommandColumn::Session => 130.0,
        CommandColumn::Folder => 170.0,
        CommandColumn::Command => 0.0,
        CommandColumn::Exit => 48.0,
        CommandColumn::Duration => 72.0,
    };
    let used: f32 = CommandColumn::ALL.iter().map(|c| fixed(*c)).sum();
    CommandColumn::ALL
        .iter()
        .map(|c| match c {
            CommandColumn::Command => (total - used).max(140.0),
            other => fixed(*other),
        })
        .collect()
}

/// Wire name of a Commands-tab action sent to the main window.
pub fn command_action_name(item: CommandMenuItem) -> &'static str {
    match item {
        CommandMenuItem::InsertAtPrompt => "insert",
        CommandMenuItem::RunAgain => "run",
        CommandMenuItem::RunInNewTab => "newTab",
        CommandMenuItem::SaveAsCommand => "save",
    }
}

#[cfg(windows)]
pub use imp::SessionsWindowHost;

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use atlasterm_core::registry::{unix_now_secs, SessionQuery, SessionRecord, ShellCommandWithSession};
    use atlasterm_core::session::Axis;
    use atlasterm_core::sessions_view::{
        agent_choices, command_cell, section_choices, session_cell, visible_row_range, Column,
        CommandAction, CommandColumn, CommandMenuItem, CommandsView, PickOutcome,
        ResumePlacement, Scope, SessionAction, SessionMenuItem, SessionRow, SessionsTab,
        SessionsView, TimeContext, COMMAND_LOAD_LIMIT, WINDOW_HEIGHT, WINDOW_TITLE,
        WINDOW_WIDTH,
    };
    use atlasterm_core::agents::AgentState;
    use atlasterm_core::theme::Rgb;
    use atlasterm_core::ui_kit::{
        Clipboard, KeyModifiers, MouseButton, Point, Rect, ScrollState, TextInputOutcome,
        TextInputState, TextKey, UiPalette,
    };
    use atlasterm_win::d2d_painter::{D2DPainter, TextAlign, UiFont, UiFontSize};
    use atlasterm_win::d2d_window::{
        system_prefers_dark, D2DWindow, Modifiers, WindowConfig, WindowContext, WindowEvent,
        WindowHandler, WindowWaker,
    };
    use atlasterm_win::menus::{track_raw_popup_id, RawMenuItem};
    use serde_json::json;
    use tracing::warn;

    use super::{command_action_name, command_column_widths, column_widths, ui_palette, CLASS_NAME, COMMAND_ACTION_EVENT};
    use crate::api_host::{emit_json, UiEventSink};
    use crate::registry_commands::{self, PickSlotTarget, SessionsWindowParams};
    use crate::AppState;

    const TOOLBAR_H: f32 = 40.0;
    const BANNER_H: f32 = 30.0;
    const HEADER_H: f32 = 24.0;
    const ROW_H: f32 = 22.0;
    const DETAIL_H: f32 = 124.0;
    const PREVIEW_H: f32 = 150.0;

    /// Requests the main window sends to an open Sessions window.
    enum Request {
        Params(SessionsWindowParams),
        Refresh,
    }

    type Inbox = Rc<RefCell<Vec<Request>>>;

    /// Owner-side handle kept by the main window: opens, raises, refreshes and closes the one
    /// Sessions window.
    #[derive(Default)]
    pub struct SessionsWindowHost {
        window: Option<D2DWindow>,
        waker: Option<WindowWaker>,
        inbox: Inbox,
    }

    impl SessionsWindowHost {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn is_open(&self) -> bool {
            self.window.as_ref().is_some_and(D2DWindow::is_open)
        }

        /// Opens the window (or raises the open one) and applies `params` (tab, search, slot pick).
        pub fn open(
            &mut self,
            state: &Arc<AppState>,
            ui: &Arc<dyn UiEventSink>,
            params: SessionsWindowParams,
        ) {
            if self.is_open() {
                self.inbox.borrow_mut().push(Request::Params(params));
                if let Some(w) = &self.waker {
                    w.wake();
                }
                if let Some(w) = &self.window {
                    w.raise();
                }
                return;
            }
            self.inbox.borrow_mut().clear();
            let handler = SessionsWindow::new(
                Arc::clone(state),
                Arc::clone(ui),
                Rc::clone(&self.inbox),
                params,
            );
            match D2DWindow::create(
                WindowConfig {
                    class_name: CLASS_NAME,
                    title: WINDOW_TITLE.to_string(),
                    width: WINDOW_WIDTH as f32,
                    height: WINDOW_HEIGHT as f32,
                    accept_files: false,
                    quit_on_destroy: false,
                    ..WindowConfig::default()
                },
                Box::new(handler),
            ) {
                Ok(window) => {
                    self.waker = Some(window.waker());
                    window.show();
                    window.raise();
                    self.window = Some(window);
                }
                Err(err) => warn!(error = %err, "failed to create the Sessions window"),
            }
        }

        /// Re-reads the registry (after `registry-changed`).
        pub fn refresh(&self) {
            if self.is_open() {
                self.inbox.borrow_mut().push(Request::Refresh);
                if let Some(w) = &self.waker {
                    w.wake();
                }
            }
        }

        pub fn close(&mut self) {
            if let Some(window) = self.window.take() {
                window.destroy();
            }
            self.waker = None;
            self.inbox.borrow_mut().clear();
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Hit {
        Tab(SessionsTab),
        Search,
        AgentFilter,
        SectionFilter,
        Scope,
        Resumable,
        CancelPick,
        Header(Column),
        Row(usize),
        CommandRow(usize),
        ConfirmYes,
        ConfirmNo,
    }

    struct SessionsWindow {
        state: Arc<AppState>,
        ui: Arc<dyn UiEventSink>,
        inbox: Inbox,
        hwnd: isize,
        dpi: u32,
        width: f32,
        height: f32,
        palette: UiPalette,
        tab: SessionsTab,
        view: SessionsView,
        commands_view: CommandsView,
        records: Vec<SessionRecord>,
        rows: Vec<SessionRow>,
        agents: Vec<String>,
        sections: Vec<(String, String)>,
        commands: Vec<ShellCommandWithSession>,
        search: TextInputState,
        search_focused: bool,
        scroll: ScrollState,
        pick_target: Option<PickSlotTarget>,
        rename: Option<(String, TextInputState)>,
        confirm: Option<(String, String)>,
        notice: Option<String>,
        pointer: Point,
        hits: Vec<(Rect, Hit)>,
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

    fn text_key(vk: u16, m: Modifiers) -> Option<TextKey> {
        Some(match vk {
            0x25 => TextKey::Left,
            0x27 => TextKey::Right,
            0x24 => TextKey::Home,
            0x23 => TextKey::End,
            0x08 => TextKey::Backspace,
            0x2E => TextKey::Delete,
            0x0D => TextKey::Enter,
            0x1B => TextKey::Escape,
            0x41..=0x5A if m.ctrl => TextKey::Char((vk as u8 as char).to_ascii_lowercase()),
            _ => return None,
        })
    }

    fn tmods(m: Modifiers) -> KeyModifiers {
        KeyModifiers {
            ctrl: m.ctrl,
            shift: m.shift,
            alt: m.alt,
        }
    }

    impl SessionsWindow {
        fn new(
            state: Arc<AppState>,
            ui: Arc<dyn UiEventSink>,
            inbox: Inbox,
            params: SessionsWindowParams,
        ) -> Self {
            let cfg = state.config.load();
            let mut window = Self {
                palette: ui_palette(cfg.appearance, system_prefers_dark()),
                view: SessionsView::from_config(&cfg),
                state,
                ui,
                inbox,
                hwnd: 0,
                dpi: 96,
                width: WINDOW_WIDTH as f32,
                height: WINDOW_HEIGHT as f32,
                tab: SessionsTab::Sessions,
                commands_view: CommandsView::default(),
                records: Vec::new(),
                rows: Vec::new(),
                agents: Vec::new(),
                sections: Vec::new(),
                commands: Vec::new(),
                search: TextInputState::single_line(""),
                search_focused: false,
                scroll: ScrollState::new(0.0, 0.0),
                pick_target: None,
                rename: None,
                confirm: None,
                notice: None,
                pointer: Point::new(0.0, 0.0),
                hits: Vec::new(),
            };
            window.apply_params(params, true);
            window.reload();
            window
        }

        fn apply_params(&mut self, params: SessionsWindowParams, opened_now: bool) {
            if let Some(tab) = params.tab.as_deref() {
                self.tab = if tab.eq_ignore_ascii_case("commands") {
                    SessionsTab::Commands
                } else {
                    SessionsTab::Sessions
                };
            }
            if let Some(search) = params.search {
                self.search.set_text(&search);
                self.view.set_search(search.clone());
                self.commands_view.set_search(search);
            }
            if let Some(id) = params.session_id {
                self.view.select(id.clone());
                if self.tab == SessionsTab::Commands {
                    self.commands_view.set_session_filter(Some(id));
                }
            }
            if let Some(target) = params.pick_target {
                self.tab = SessionsTab::Sessions;
                self.view.begin_slot_pick(target.slot, opened_now);
                self.pick_target = Some(target);
            }
        }

        fn time(&self) -> TimeContext {
            TimeContext::local_now()
        }

        fn reload(&mut self) {
            let time = self.time();
            match self.tab {
                SessionsTab::Sessions => {
                    self.records = registry_commands::registry_list_sessions(
                        &self.state,
                        Some(self.view.registry_query(&time)),
                    );
                    let all = registry_commands::registry_list_sessions(
                        &self.state,
                        Some(SessionQuery {
                            limit: Some(atlasterm_core::sessions_view::SESSION_LOAD_LIMIT),
                            ..SessionQuery::default()
                        }),
                    );
                    self.agents = agent_choices(&all);
                    self.sections = section_choices(&all);
                    self.rows = self.view.rows(&self.records, &time);
                    let viewport = self.table_rect().height - HEADER_H;
                    self.scroll
                        .set_extent(self.rows.len() as f32 * ROW_H, viewport.max(0.0));
                }
                SessionsTab::Commands => {
                    self.commands = registry_commands::commands_search(
                        &self.state,
                        self.commands_view.search().to_string(),
                        Some(COMMAND_LOAD_LIMIT),
                        self.commands_view.session_filter().map(str::to_string),
                    );
                    let n = self.commands_view.rows(&self.commands).len();
                    let viewport = self.table_rect().height - HEADER_H;
                    self.scroll.set_extent(n as f32 * ROW_H, viewport.max(0.0));
                }
            }
        }

        fn refilter(&mut self) {
            let time = self.time();
            self.rows = self.view.rows(&self.records, &time);
        }

        fn body_top(&self) -> f32 {
            TOOLBAR_H + if self.view.is_picking() { BANNER_H } else { 0.0 }
        }

        fn table_rect(&self) -> Rect {
            let bottom = match self.tab {
                SessionsTab::Sessions => DETAIL_H,
                SessionsTab::Commands => PREVIEW_H,
            };
            let top = self.body_top();
            Rect::new(0.0, top, self.width, (self.height - top - bottom).max(HEADER_H))
        }

        fn selected_index(&self) -> Option<usize> {
            self.rows.iter().position(|r| r.selected)
        }

        fn close_window(&self) {
            atlasterm_win::shell_ui::post_close(self.hwnd);
        }

        fn screen_point(&self, p: Point) -> (i32, i32) {
            let scale = self.dpi as f32 / 96.0;
            atlasterm_win::shell_ui::client_to_screen(
                self.hwnd,
                (p.x * scale) as i32,
                (p.y * scale) as i32,
            )
        }

        fn popup(&self, p: Point, labels: &[(String, bool)]) -> Option<usize> {
            let items: Vec<RawMenuItem> = labels
                .iter()
                .enumerate()
                .map(|(i, (label, enabled))| RawMenuItem::Item {
                    id: i as u32 + 1,
                    label: label.clone(),
                    enabled: *enabled,
                })
                .collect();
            let (x, y) = self.screen_point(p);
            track_raw_popup_id(self.hwnd, &items, x, y)
                .ok()
                .flatten()
                .map(|id| id as usize - 1)
        }

        // -------------------------------------------------------------- actions

        fn act(&mut self, action: SessionAction) {
            let state = Arc::clone(&self.state);
            match action {
                SessionAction::None => {}
                SessionAction::FocusPane { pane_id, .. } => {
                    let payload = crate::session_focus_pane(&state, pane_id);
                    self.ui.emit_session_updated(&payload);
                    self.ui.emit_event("focus-main-window", serde_json::Value::Null);
                }
                SessionAction::Resume {
                    session_id,
                    placement,
                } => self.resume(&session_id, placement),
                SessionAction::Pick(PickOutcome::Fill {
                    session_id,
                    close_window,
                    ..
                }) => {
                    let target = self.pick_target.take();
                    match registry_commands::registry_resume_session(
                        self.ui.as_ref(),
                        &state,
                        session_id,
                        target,
                    ) {
                        Ok(_) if close_window => self.close_window(),
                        Ok(_) => {}
                        Err(err) => self.notice = Some(err),
                    }
                }
                SessionAction::Pick(PickOutcome::Refused { reason })
                | SessionAction::Blocked { reason } => self.notice = Some(reason),
                SessionAction::Pick(PickOutcome::NotPicking) => {}
                SessionAction::CopyText(text) => {
                    let _ = atlasterm_win::clipboard::write_text(&text);
                    self.notice = Some("Copied".into());
                }
                SessionAction::RevealFolder(path) => {
                    let _ = atlasterm_win::shell_ui::open_folder(std::path::Path::new(&path));
                }
                SessionAction::BeginRename {
                    session_id,
                    current,
                } => {
                    let mut input = TextInputState::single_line(&current);
                    input.select_all();
                    self.rename = Some((session_id, input));
                }
                SessionAction::ConfirmForget { session_id, prompt } => {
                    self.confirm = Some((session_id, prompt));
                }
            }
            self.reload();
        }

        fn resume(&mut self, session_id: &str, placement: ResumePlacement) {
            let state = Arc::clone(&self.state);
            if placement == ResumePlacement::SplitRight {
                if let Some(result) = self.resume_split_right(session_id) {
                    if let Err(err) = result {
                        self.notice = Some(err);
                    }
                    return;
                }
            }
            match registry_commands::registry_resume_session(
                self.ui.as_ref(),
                &state,
                session_id.to_string(),
                None,
            ) {
                Ok(_) => {}
                Err(err) => self.notice = Some(err),
            }
        }

        /// Splits the main window's focused pane and types the resume command into the new
        /// pane. `None` when there is no focused pane (falls back to the default placement).
        fn resume_split_right(&mut self, session_id: &str) -> Option<Result<(), String>> {
            let snapshot = self.state.sessions.snapshot();
            let ws = crate::shell_window::logic::focused_section(&snapshot.session)?;
            let tab = ws
                .selected_tab_id
                .as_deref()
                .and_then(|id| ws.tabs.iter().find(|t| t.id == id))
                .or_else(|| ws.tabs.first())?;
            let pane = tab
                .focused_pane_id
                .clone()
                .or_else(|| tab.layout.panes().first().map(|p| p.id.clone()))?;
            let record = self.state.registry.get(session_id)?;
            let payload = crate::session_split_pane(&self.state, pane, Axis::Horizontal, None, None);
            let Some(new_pane) = payload.created_id.clone() else {
                return Some(Err("Could not split the focused pane".into()));
            };
            self.ui.emit_session_updated(&payload);
            if record.is_shell() {
                self.state
                    .pending_shell_resumes
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(new_pane.clone(), record.id.clone());
            } else {
                self.state.registry.resumed(
                    &record.id,
                    &new_pane,
                    Some(&new_pane),
                    &record.cwd,
                    unix_now_secs(),
                );
                if let Some(argv) = record.resume_command.as_deref().filter(|a| !a.is_empty()) {
                    let kind = self
                        .state
                        .sessions
                        .available_shells()
                        .into_iter()
                        .find(|s| s.is_default)
                        .map(|s| s.kind)
                        .unwrap_or(atlasterm_core::terminal::ShellKind::WindowsPowerShell);
                    let style = atlasterm_core::agents::resume::ShellQuotingStyle::from(kind);
                    let line = atlasterm_core::agents::resume::format_command(argv, style);
                    self.ui.emit_resume_pane_command(&new_pane, &line);
                }
            }
            self.ui.emit_registry_changed();
            self.ui.emit_event("focus-main-window", serde_json::Value::Null);
            Some(Ok(()))
        }

        fn command_action(&mut self, item: CommandMenuItem) {
            let Some(row) = self.commands_view.selected(&self.commands) else {
                return;
            };
            let action = CommandAction::of(row, item);
            emit_json(
                self.ui.as_ref(),
                COMMAND_ACTION_EVENT,
                &json!({
                    "item": command_action_name(action.item),
                    "command": action.command,
                    "cwd": action.cwd,
                    "commandId": action.command_id,
                }),
            );
            if item != CommandMenuItem::SaveAsCommand {
                self.ui.emit_event("focus-main-window", serde_json::Value::Null);
            }
        }

        fn activate_selected(&mut self) {
            match self.tab {
                SessionsTab::Sessions => {
                    if let Some(record) = self.selected_index().map(|i| self.rows[i].record.clone()) {
                        let action = self.view.activate(&record);
                        self.act(action);
                    }
                }
                SessionsTab::Commands => self.command_action(CommandMenuItem::InsertAtPrompt),
            }
        }

        fn cancel_pick(&mut self) {
            if let Some(target) = self.view.cancel_pick() {
                self.pick_target = None;
                if target.close_after_pick {
                    self.close_window();
                    return;
                }
                self.reload();
            }
        }

        fn set_search(&mut self, text: String) {
            match self.tab {
                SessionsTab::Sessions => {
                    self.view.set_search(text);
                    self.refilter();
                }
                SessionsTab::Commands => {
                    self.commands_view.set_search(text);
                    self.reload();
                }
            }
        }

        fn move_selection(&mut self, delta: isize) {
            match self.tab {
                SessionsTab::Sessions => {
                    if self.rows.is_empty() {
                        return;
                    }
                    let cur = self.selected_index().unwrap_or(0) as isize;
                    let next = (cur + delta).clamp(0, self.rows.len() as isize - 1) as usize;
                    let id = self.rows[next].record.id.clone();
                    self.view.select(id);
                    self.refilter();
                    self.scroll.scroll_into_view(next as f32 * ROW_H, ROW_H);
                }
                SessionsTab::Commands => {
                    let rows = self.commands_view.rows(&self.commands);
                    if rows.is_empty() {
                        return;
                    }
                    let cur = self
                        .commands_view
                        .selected(&self.commands)
                        .and_then(|s| rows.iter().position(|r| r.record.id == s.record.id))
                        .unwrap_or(0) as isize;
                    let next = (cur + delta).clamp(0, rows.len() as isize - 1) as usize;
                    let id = rows[next].record.id;
                    self.commands_view.select(id);
                    self.scroll.scroll_into_view(next as f32 * ROW_H, ROW_H);
                }
            }
        }

        // -------------------------------------------------------------- input

        fn mouse_down(&mut self, p: Point, button: MouseButton, double: bool) {
            let hit = self.hits.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, h)| h.clone());
            if self.confirm.is_some() {
                match hit {
                    Some(Hit::ConfirmYes) => self.forget_confirmed(),
                    Some(Hit::ConfirmNo) => self.confirm = None,
                    _ => {}
                }
                return;
            }
            self.search_focused = matches!(hit, Some(Hit::Search));
            let Some(hit) = hit else { return };
            match (hit, button) {
                (Hit::Tab(tab), MouseButton::Left) => {
                    if self.tab != tab {
                        self.tab = tab;
                        let text = match tab {
                            SessionsTab::Sessions => self.view.filter().search.clone(),
                            SessionsTab::Commands => self.commands_view.search().to_string(),
                        };
                        self.search.set_text(&text);
                        self.scroll.scroll_to(0.0);
                        self.reload();
                    }
                }
                (Hit::AgentFilter, _) => {
                    let mut labels = vec![("All agents".to_string(), true)];
                    labels.extend(self.agents.iter().map(|a| (a.clone(), true)));
                    if let Some(i) = self.popup(p, &labels) {
                        self.view.set_agent_filter((i > 0).then(|| self.agents[i - 1].clone()));
                        self.reload();
                    }
                }
                (Hit::SectionFilter, _) => {
                    let mut labels = vec![("All sections".to_string(), true)];
                    labels.extend(self.sections.iter().map(|(_, name)| (name.clone(), true)));
                    if let Some(i) = self.popup(p, &labels) {
                        self.view
                            .set_section_filter((i > 0).then(|| self.sections[i - 1].0.clone()));
                        self.reload();
                    }
                }
                (Hit::Scope, _) => {
                    let labels: Vec<(String, bool)> =
                        Scope::ALL.iter().map(|s| (s.label().to_string(), true)).collect();
                    if let Some(i) = self.popup(p, &labels) {
                        self.view.set_scope(Scope::ALL[i]);
                        self.reload();
                    }
                }
                (Hit::Resumable, MouseButton::Left) => {
                    if !self.view.is_picking() {
                        let on = !self.view.resumable_only();
                        self.view.set_resumable_only(on);
                        self.reload();
                    }
                }
                (Hit::CancelPick, MouseButton::Left) => self.cancel_pick(),
                (Hit::Header(col), MouseButton::Left) => {
                    self.view.click_header(col);
                    self.refilter();
                }
                (Hit::Header(_), MouseButton::Right) => self.toggle_panel_column(),
                (Hit::Row(i), button) => {
                    let Some(record) = self.rows.get(i).map(|r| r.record.clone()) else {
                        return;
                    };
                    self.view.select(record.id.clone());
                    self.refilter();
                    match button {
                        MouseButton::Left if double => {
                            let action = self.view.activate(&record);
                            self.act(action);
                        }
                        MouseButton::Right => {
                            let labels: Vec<(String, bool)> = SessionMenuItem::ALL
                                .iter()
                                .map(|m| (m.label().to_string(), m.enabled_for(&record)))
                                .collect();
                            if let Some(i) = self.popup(p, &labels) {
                                let action = self.view.menu_action(&record, SessionMenuItem::ALL[i]);
                                self.act(action);
                            }
                        }
                        _ => {}
                    }
                }
                (Hit::CommandRow(i), button) => {
                    let Some(id) = self.commands_view.rows(&self.commands).get(i).map(|r| r.record.id)
                    else {
                        return;
                    };
                    self.commands_view.select(id);
                    match button {
                        MouseButton::Left if double => {
                            self.command_action(CommandMenuItem::InsertAtPrompt)
                        }
                        MouseButton::Right => {
                            let labels: Vec<(String, bool)> = CommandMenuItem::ALL
                                .iter()
                                .map(|m| (m.label().to_string(), true))
                                .collect();
                            if let Some(i) = self.popup(p, &labels) {
                                self.command_action(CommandMenuItem::ALL[i]);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        fn toggle_panel_column(&mut self) {
            self.view.toggle_panel_column();
            let view = self.view.clone();
            if let Ok(cfg) = self.state.config.update(|c| view.apply_to(c)) {
                emit_json(self.ui.as_ref(), "config-changed", &cfg);
            }
            self.refilter();
        }

        fn forget_confirmed(&mut self) {
            if let Some((id, _)) = self.confirm.take() {
                registry_commands::registry_forget_session(self.ui.as_ref(), &self.state, id);
                self.reload();
            }
        }

        fn key_down(&mut self, vk: u16, m: Modifiers) {
            if let Some((id, input)) = self.rename.as_mut() {
                if let Some(key) = text_key(vk, m) {
                    match input.handle_key(key, tmods(m), &mut SystemClipboard) {
                        TextInputOutcome::Commit(text) => {
                            let id = id.clone();
                            self.rename = None;
                            if !text.trim().is_empty() {
                                registry_commands::registry_rename_session(
                                    self.ui.as_ref(),
                                    &self.state,
                                    id,
                                    text.trim().to_string(),
                                );
                            }
                            self.reload();
                        }
                        TextInputOutcome::Cancel => self.rename = None,
                        _ => {}
                    }
                }
                return;
            }
            if self.confirm.is_some() {
                match vk {
                    0x0D => self.forget_confirmed(),
                    0x1B => self.confirm = None,
                    _ => {}
                }
                return;
            }
            if self.search_focused {
                if let Some(key) = text_key(vk, m) {
                    match self.search.handle_key(key, tmods(m), &mut SystemClipboard) {
                        TextInputOutcome::Edited => {
                            let text = self.search.text().to_string();
                            self.set_search(text);
                        }
                        TextInputOutcome::Cancel => self.search_focused = false,
                        TextInputOutcome::Commit(_) => {
                            self.search_focused = false;
                            self.activate_selected();
                        }
                        _ => {}
                    }
                    return;
                }
            }
            match vk {
                0x26 => self.move_selection(-1),
                0x28 => self.move_selection(1),
                0x0D => self.activate_selected(),
                0x1B if self.view.is_picking() => self.cancel_pick(),
                0x1B => self.close_window(),
                0x46 if m.ctrl => self.search_focused = true,
                0x43 if m.ctrl && self.tab == SessionsTab::Commands => {
                    if let Some(out) = self.commands_view.output_preview(&self.commands) {
                        let _ = atlasterm_win::clipboard::write_text(out);
                    }
                }
                _ => {}
            }
        }

        fn char_input(&mut self, ch: char) {
            if ch.is_control() {
                return;
            }
            if let Some((_, input)) = self.rename.as_mut() {
                input.insert_char(ch);
                return;
            }
            if self.confirm.is_some() {
                return;
            }
            // Typing anywhere starts a search.
            self.search_focused = true;
            self.search.insert_char(ch);
            let text = self.search.text().to_string();
            self.set_search(text);
        }

        fn drain_inbox(&mut self) {
            let requests: Vec<Request> = std::mem::take(&mut *self.inbox.borrow_mut());
            for request in requests {
                match request {
                    Request::Params(params) => self.apply_params(params, false),
                    Request::Refresh => {}
                }
            }
            let cfg = self.state.config.load();
            self.palette = ui_palette(cfg.appearance, system_prefers_dark());
            self.reload();
        }

        // -------------------------------------------------------------- painting

        fn text(&self, painter: &mut D2DPainter, text: &str, rect: Rect, color: Rgb, font: UiFont, align: TextAlign) {
            let r = Rect::new(rect.x, rect.y + (rect.height - 16.0) / 2.0, rect.width, 16.0);
            painter.draw_text_clipped(text, font, r, color, align);
        }

        fn pill(&mut self, painter: &mut D2DPainter, rect: Rect, label: &str, active: bool, hit: Hit) {
            let pal = self.palette;
            painter.fill_rounded_rect(rect, 4.0, if active { pal.working } else { pal.elevated });
            let fg = if active { pal.canvas } else { pal.text };
            self.text(painter, label, rect, fg, UiFont::Regular(UiFontSize::S12), TextAlign::Center);
            self.hits.push((rect, hit));
        }

        fn state_color(&self, record: &SessionRecord) -> Rgb {
            if !record.is_open() {
                return self.palette.muted;
            }
            match record.last_state {
                AgentState::Blocked => self.palette.blocked,
                AgentState::Working => self.palette.working,
                AgentState::Done => self.palette.done,
                _ => self.palette.muted,
            }
        }

        fn paint_toolbar(&mut self, painter: &mut D2DPainter) {
            let pal = self.palette;
            let bar = Rect::new(0.0, 0.0, self.width, TOOLBAR_H);
            painter.fill_rect(bar, pal.panel);
            painter.draw_line(Point::new(0.0, TOOLBAR_H - 0.5), Point::new(self.width, TOOLBAR_H - 0.5), pal.border, 1.0);
            let y = 7.0;
            self.pill(painter, Rect::new(10.0, y, 78.0, 26.0), "Sessions", self.tab == SessionsTab::Sessions, Hit::Tab(SessionsTab::Sessions));
            self.pill(painter, Rect::new(92.0, y, 84.0, 26.0), "Commands", self.tab == SessionsTab::Commands, Hit::Tab(SessionsTab::Commands));
            let search = Rect::new(188.0, y, 220.0, 26.0);
            painter.fill_rounded_rect(search, 4.0, pal.canvas);
            painter.stroke_rect(search, if self.search_focused { pal.working } else { pal.border });
            let (text, color) = if self.search.text().is_empty() && !self.search_focused {
                ("Search", pal.muted)
            } else {
                (self.search.text(), pal.text)
            };
            let text = text.to_string();
            self.text(painter, &text, search.inset(8.0, 0.0), color, UiFont::Regular(UiFontSize::S12), TextAlign::Leading);
            self.hits.push((search, Hit::Search));
            if self.tab == SessionsTab::Commands {
                return;
            }
            let agent = self.view.filter().agent.clone().unwrap_or_else(|| "All".into());
            let section = self
                .view
                .filter()
                .section
                .as_ref()
                .and_then(|root| self.sections.iter().find(|(r, _)| r == root).map(|(_, n)| n.clone()))
                .unwrap_or_else(|| "All".into());
            let mut x = 418.0;
            for (label, hit, w) in [
                (format!("Agent: {agent} \u{25BE}"), Hit::AgentFilter, 126.0),
                (format!("Section: {section} \u{25BE}"), Hit::SectionFilter, 140.0),
                (format!("Scope: {} \u{25BE}", self.view.scope().label()), Hit::Scope, 120.0),
            ] {
                self.pill(painter, Rect::new(x, y, w, 26.0), &label, false, hit);
                x += w + 6.0;
            }
            let check = if self.view.resumable_only() { "\u{2611}" } else { "\u{2610}" };
            let label = format!("{check} Resumable only");
            self.pill(painter, Rect::new(x, y, 120.0, 26.0), &label, false, Hit::Resumable);
        }

        fn paint_banner(&mut self, painter: &mut D2DPainter) {
            let Some(text) = self.view.pick_banner() else { return };
            let pal = self.palette;
            let bar = Rect::new(0.0, TOOLBAR_H, self.width, BANNER_H);
            painter.fill_rect(bar, pal.elevated);
            self.text(painter, &text, Rect::new(12.0, bar.y, self.width - 120.0, BANNER_H), pal.text, UiFont::Semibold(UiFontSize::S12), TextAlign::Leading);
            let cancel = Rect::new(self.width - 92.0, bar.y + 3.0, 80.0, 24.0);
            self.pill(painter, cancel, "Cancel", false, Hit::CancelPick);
        }

        fn paint_sessions(&mut self, painter: &mut D2DPainter) {
            let pal = self.palette;
            let table = self.table_rect();
            let columns = self.view.columns();
            let widths = column_widths(&columns, table.width - 16.0);
            let header = Rect::new(table.x, table.y, table.width, HEADER_H);
            painter.fill_rect(header, pal.panel);
            let mut x = 8.0;
            let sort = self.view.sort();
            for (col, w) in columns.iter().zip(&widths) {
                let r = Rect::new(x, header.y, *w, HEADER_H);
                let mut label = col.label().to_string();
                if sort.column == *col {
                    label.push_str(if sort.ascending { " \u{25B4}" } else { " \u{25BE}" });
                }
                self.text(painter, &label, r.inset(4.0, 0.0), pal.muted, UiFont::Semibold(UiFontSize::S11), TextAlign::Leading);
                self.hits.push((r, Hit::Header(*col)));
                x += w;
            }
            let body = Rect::new(table.x, table.y + HEADER_H, table.width, table.height - HEADER_H);
            self.scroll.set_extent(self.rows.len() as f32 * ROW_H, body.height);
            let offset = self.scroll.offset();
            let (first, last) = visible_row_range(offset, ROW_H, body.height, self.rows.len());
            let time = self.time();
            painter.push_clip(body);
            let mut hover_reason = None;
            for i in first..last {
                let row = self.rows[i].clone();
                let y = body.y + i as f32 * ROW_H - offset;
                let r = Rect::new(0.0, y, table.width, ROW_H);
                if row.selected {
                    painter.fill_rect(r, pal.elevated);
                }
                let color = if row.is_dimmed() { pal.muted } else { pal.text };
                if row.is_dimmed() && r.contains(self.pointer) {
                    hover_reason = row.dim_reason.clone();
                }
                let mut x = 8.0;
                for (col, w) in columns.iter().zip(&widths) {
                    let cell = Rect::new(x, y, *w, ROW_H).inset(4.0, 0.0);
                    if *col == Column::Agent {
                        let dot = self.state_color(&row.record);
                        painter.fill_rounded_rect(Rect::new(cell.x, y + 7.0, 8.0, 8.0), 4.0, dot);
                        let text = session_cell(&row.record, *col, &time);
                        self.text(painter, &text, Rect::new(cell.x + 14.0, y, cell.width - 14.0, ROW_H), color, UiFont::Regular(UiFontSize::S12), TextAlign::Leading);
                    } else {
                        let text = session_cell(&row.record, *col, &time);
                        self.text(painter, &text, Rect::new(cell.x, y, cell.width, ROW_H), color, UiFont::Regular(UiFontSize::S12), TextAlign::Leading);
                    }
                    x += w;
                }
                self.hits.push((r.intersect(&body), Hit::Row(i)));
            }
            painter.pop_clip();
            if self.rows.is_empty() {
                self.text(painter, "No sessions match these filters", body, pal.muted, UiFont::Regular(UiFontSize::S12), TextAlign::Center);
            }
            self.paint_detail(painter);
            if let Some(reason) = hover_reason {
                let w = (reason.chars().count() as f32 * 6.6 + 16.0).min(self.width - 16.0);
                let x = (self.pointer.x + 12.0).min(self.width - w - 8.0);
                let tip = Rect::new(x, self.pointer.y + 16.0, w, 22.0);
                painter.fill_rounded_rect(tip, 4.0, pal.elevated);
                painter.stroke_rect(tip, pal.border);
                self.text(painter, &reason, tip.inset(8.0, 0.0), pal.text, UiFont::Regular(UiFontSize::S11), TextAlign::Leading);
            }
        }

        fn paint_detail(&mut self, painter: &mut D2DPainter) {
            let pal = self.palette;
            let area = Rect::new(0.0, self.height - DETAIL_H, self.width, DETAIL_H);
            painter.fill_rect(area, pal.panel);
            painter.draw_line(Point::new(0.0, area.y + 0.5), Point::new(self.width, area.y + 0.5), pal.border, 1.0);
            let time = self.time();
            let detail = self.view.detail(&self.records, &time);
            let mut y = area.y + 8.0;
            let line = |s: &Self, painter: &mut D2DPainter, y: &mut f32, k: &str, v: &str| {
                s.text(painter, k, Rect::new(12.0, *y, 110.0, 16.0), pal.muted, UiFont::Regular(UiFontSize::S11), TextAlign::Leading);
                s.text(painter, v, Rect::new(124.0, *y, s.width - 136.0, 16.0), pal.text, UiFont::Mono(UiFontSize::S11), TextAlign::Leading);
                *y += 17.0;
            };
            if let Some((_, input)) = &self.rename {
                let text = input.text().to_string();
                self.text(painter, "Rename", Rect::new(12.0, y, 110.0, 20.0), pal.muted, UiFont::Regular(UiFontSize::S11), TextAlign::Leading);
                let field = Rect::new(124.0, y, 320.0, 22.0);
                painter.fill_rounded_rect(field, 4.0, pal.canvas);
                painter.stroke_rect(field, pal.working);
                self.text(painter, &text, field.inset(6.0, 0.0), pal.text, UiFont::Regular(UiFontSize::S12), TextAlign::Leading);
                y += 26.0;
            }
            if let Some(d) = detail {
                line(self, painter, &mut y, "Folder", &d.cwd);
                line(self, painter, &mut y, "Session ID", &d.session_id);
                line(self, painter, &mut y, "Resume", d.resume_command.as_deref().unwrap_or("\u{2014}"));
                line(self, painter, &mut y, "Launch", &d.launch_command);
                line(self, painter, &mut y, "Summary", d.summary.as_deref().unwrap_or("\u{2014}"));
                if self.view.panel_column_visible() {
                    line(self, painter, &mut y, "Panel", d.panel.as_deref().unwrap_or("\u{2014}"));
                }
            }
            if let Some(notice) = &self.notice {
                let notice = notice.clone();
                self.text(painter, &notice, Rect::new(12.0, self.height - 20.0, self.width - 24.0, 16.0), pal.blocked, UiFont::Regular(UiFontSize::S11), TextAlign::Trailing);
            }
        }

        fn paint_commands(&mut self, painter: &mut D2DPainter) {
            let pal = self.palette;
            let table = self.table_rect();
            let widths = command_column_widths(table.width - 16.0);
            let header = Rect::new(table.x, table.y, table.width, HEADER_H);
            painter.fill_rect(header, pal.panel);
            let mut x = 8.0;
            for (col, w) in CommandColumn::ALL.iter().zip(&widths) {
                self.text(painter, col.label(), Rect::new(x + 4.0, header.y, *w - 8.0, HEADER_H), pal.muted, UiFont::Semibold(UiFontSize::S11), TextAlign::Leading);
                x += w;
            }
            let body = Rect::new(table.x, table.y + HEADER_H, table.width, table.height - HEADER_H);
            let rows: Vec<ShellCommandWithSession> =
                self.commands_view.rows(&self.commands).into_iter().cloned().collect();
            self.scroll.set_extent(rows.len() as f32 * ROW_H, body.height);
            let offset = self.scroll.offset();
            let (first, last) = visible_row_range(offset, ROW_H, body.height, rows.len());
            let selected = self.commands_view.selected(&self.commands).map(|c| c.record.id);
            let time = self.time();
            painter.push_clip(body);
            for (i, row) in rows.iter().enumerate().take(last).skip(first) {
                let y = body.y + i as f32 * ROW_H - offset;
                let r = Rect::new(0.0, y, table.width, ROW_H);
                if selected == Some(row.record.id) {
                    painter.fill_rect(r, pal.elevated);
                }
                let mut x = 8.0;
                for (col, w) in CommandColumn::ALL.iter().zip(&widths) {
                    let text = command_cell(row, *col, &time);
                    let font = if *col == CommandColumn::Command {
                        UiFont::Mono(UiFontSize::S12)
                    } else {
                        UiFont::Regular(UiFontSize::S12)
                    };
                    let color = if *col == CommandColumn::Exit && row.record.exit_code.is_some_and(|c| c != 0) {
                        pal.blocked
                    } else {
                        pal.text
                    };
                    self.text(painter, &text, Rect::new(x + 4.0, y, *w - 8.0, ROW_H), color, font, TextAlign::Leading);
                    x += w;
                }
                self.hits.push((r.intersect(&body), Hit::CommandRow(i)));
            }
            painter.pop_clip();
            if rows.is_empty() {
                self.text(painter, "No commands recorded", body, pal.muted, UiFont::Regular(UiFontSize::S12), TextAlign::Center);
            }
            let area = Rect::new(0.0, self.height - PREVIEW_H, self.width, PREVIEW_H);
            painter.fill_rect(area, pal.canvas);
            painter.draw_line(Point::new(0.0, area.y + 0.5), Point::new(self.width, area.y + 0.5), pal.border, 1.0);
            let output = self
                .commands_view
                .output_preview(&self.commands)
                .unwrap_or("No output recorded")
                .to_string();
            painter.push_clip(area.inset(1.0, 1.0));
            for (n, line) in output.lines().take(((PREVIEW_H - 12.0) / 15.0) as usize).enumerate() {
                let r = Rect::new(12.0, area.y + 6.0 + n as f32 * 15.0, self.width - 24.0, 15.0);
                painter.draw_text_clipped(line, UiFont::Mono(UiFontSize::S11), r, pal.text, TextAlign::Leading);
            }
            painter.pop_clip();
        }

        fn paint_confirm(&mut self, painter: &mut D2DPainter) {
            let Some((_, prompt)) = self.confirm.clone() else { return };
            let pal = self.palette;
            painter.fill_rect_alpha(Rect::new(0.0, 0.0, self.width, self.height), Rgb::new(0, 0, 0), 0.45);
            let card = Rect::new((self.width - 420.0) / 2.0, (self.height - 120.0) / 2.0, 420.0, 120.0);
            painter.fill_rounded_rect(card, 8.0, pal.panel);
            painter.stroke_rect(card, pal.border);
            self.text(painter, &prompt, Rect::new(card.x + 20.0, card.y + 22.0, card.width - 40.0, 20.0), pal.text, UiFont::Regular(UiFontSize::S12), TextAlign::Leading);
            let yes = Rect::new(card.right() - 104.0, card.bottom() - 46.0, 84.0, 28.0);
            let no = Rect::new(card.right() - 196.0, card.bottom() - 46.0, 84.0, 28.0);
            self.pill(painter, no, "Cancel", false, Hit::ConfirmNo);
            self.pill(painter, yes, "Forget", true, Hit::ConfirmYes);
        }
    }

    impl WindowHandler for SessionsWindow {
        fn on_event(&mut self, ctx: &WindowContext, event: WindowEvent) -> bool {
            self.hwnd = ctx.hwnd();
            self.dpi = ctx.dpi();
            match event {
                WindowEvent::Resized { width, height } => {
                    self.width = width;
                    self.height = height;
                    true
                }
                WindowEvent::Wake => {
                    self.drain_inbox();
                    true
                }
                WindowEvent::MouseDown {
                    button,
                    point,
                    double,
                    ..
                } => {
                    self.notice = None;
                    self.mouse_down(point, button, double);
                    true
                }
                WindowEvent::MouseMove { point, .. } => {
                    let was = self.pointer;
                    self.pointer = point;
                    let row = |p: Point| self.hits.iter().find(|(r, h)| matches!(h, Hit::Row(_)) && r.contains(p)).map(|(_, h)| h.clone());
                    row(was) != row(point)
                }
                WindowEvent::Wheel { delta, .. } => self.scroll.wheel((delta * 120.0) as i32, ROW_H * 3.0),
                WindowEvent::KeyDown { vk, modifiers, .. } => {
                    self.key_down(vk, modifiers);
                    true
                }
                WindowEvent::Char(ch) => {
                    self.char_input(ch);
                    true
                }
                WindowEvent::ThemeChanged { dark } => {
                    self.palette = ui_palette(self.state.config.load().appearance, dark);
                    true
                }
                _ => false,
            }
        }

        fn paint(&mut self, painter: &mut D2DPainter) {
            self.hits.clear();
            match self.tab {
                SessionsTab::Sessions => self.paint_sessions(painter),
                SessionsTab::Commands => self.paint_commands(painter),
            }
            self.paint_banner(painter);
            self.paint_toolbar(painter);
            self.paint_confirm(painter);
        }

        fn clear_color(&self) -> Rgb {
            self.palette.canvas
        }

        fn on_destroy(&mut self) {
            self.inbox.borrow_mut().clear();
            self.records.clear();
            self.rows.clear();
            self.commands.clear();
            self.hits.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_column_takes_the_remaining_width() {
        let cols = Column::columns(false);
        let widths = column_widths(&cols, 944.0);
        let total: f32 = widths.iter().sum();
        assert!((total - 944.0).abs() < 0.5);
        let narrow = column_widths(&cols, 300.0);
        assert_eq!(narrow[1], 120.0);
    }

    #[test]
    fn command_actions_have_stable_wire_names() {
        let names: Vec<&str> = CommandMenuItem::ALL.iter().map(|m| command_action_name(*m)).collect();
        assert_eq!(names, ["insert", "run", "newTab", "save"]);
    }
}
