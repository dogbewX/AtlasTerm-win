//! Pure-Rust view model for the native Sessions window (spec 10 §2, `Ctrl+Alt+H`).
//!
//! The window (`atlasterm-app::sessions_window`) loads rows from `SessionRegistry` /
//! `CommandLogStore`, hands them to [`SessionsViewModel`], forwards toolbar, table and menu input
//! as [`SessionsIntent`]s and acts on the returned [`SessionsOutcome`]. Filtering, sorting,
//! slot-pick rules and the Commands tab ordering all live here so they are tested headlessly.
//! Time is injected through [`ScopeClock`]; nothing here reads the system clock.

use std::cmp::Ordering;

use serde_json::Value;

use crate::agents::resume::{format_command, ShellQuotingStyle};
use crate::agents::AgentState;
use crate::config::AppConfig;
use crate::registry::types::{SessionQuery, SessionRecord, ShellCommandWithSession};

pub const WINDOW_TITLE: &str = "AtlasTerm — Sessions";
pub const WINDOW_WIDTH: u32 = 960;
pub const WINDOW_HEIGHT: u32 = 540;

/// `config.json` key holding whether the optional `Panel` column is shown.
pub const PANEL_COLUMN_CONFIG_KEY: &str = "sessions_show_panel_column";

/// Rows requested from the registry per load.
pub const SESSION_LOAD_LIMIT: usize = 300;
/// Rows requested from the command log per search.
pub const COMMAND_LOAD_LIMIT: usize = 250;

const DAY_SECS: f64 = 86_400.0;

/// Whether the `Panel` column is shown (persisted in `config.json`, default hidden).
pub fn panel_column_visible(cfg: &AppConfig) -> bool {
    cfg.extra
        .get(PANEL_COLUMN_CONFIG_KEY)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Persists the `Panel` column toggle; run inside `ConfigStore::update`.
pub fn set_panel_column_visible(cfg: &mut AppConfig, visible: bool) {
    cfg.extra
        .insert(PANEL_COLUMN_CONFIG_KEY.to_string(), Value::Bool(visible));
}

// ------------------------------------------------------------------ toolbar

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionsTab {
    #[default]
    Sessions,
    Commands,
}

impl SessionsTab {
    pub const ALL: [SessionsTab; 2] = [SessionsTab::Sessions, SessionsTab::Commands];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sessions => "Sessions",
            Self::Commands => "Commands",
        }
    }
}

/// Segmented `Scope` filter (`Open · Today · 7 days · 30 days · All`, default `7 days`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    Open,
    Today,
    #[default]
    SevenDays,
    ThirtyDays,
    All,
}

impl Scope {
    pub const ALL: [Scope; 5] = [
        Scope::Open,
        Scope::Today,
        Scope::SevenDays,
        Scope::ThirtyDays,
        Scope::All,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Today => "Today",
            Self::SevenDays => "7 days",
            Self::ThirtyDays => "30 days",
            Self::All => "All",
        }
    }

    /// Lower bound on `last_active_at`, if any.
    pub fn since(self, clock: &ScopeClock) -> Option<f64> {
        match self {
            Self::Open | Self::All => None,
            Self::Today => Some(clock.start_of_today),
            Self::SevenDays => Some(clock.now - 7.0 * DAY_SECS),
            Self::ThirtyDays => Some(clock.now - 30.0 * DAY_SECS),
        }
    }

    /// Whether `record` falls inside this scope.
    pub fn includes(self, record: &SessionRecord, clock: &ScopeClock) -> bool {
        match self {
            Self::Open => record.is_open(),
            _ => self.since(clock).is_none_or(|t| record.last_active_at >= t),
        }
    }
}

/// Injected time for scope filters and relative timestamps (Unix seconds).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScopeClock {
    pub now: f64,
    /// Local midnight of the current day.
    pub start_of_today: f64,
}

impl ScopeClock {
    pub fn new(now: f64, start_of_today: f64) -> Self {
        Self {
            now,
            start_of_today,
        }
    }
}

/// Toolbar filters for the Sessions table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SessionFilter {
    /// Matches title, summary, cwd and session id (case-insensitive).
    pub search: String,
    /// `agent_kind`; `None` is *All agents*.
    pub agent: Option<String>,
    /// Section (workspace root); `None` is *All sections*.
    pub section: Option<String>,
    pub scope: Scope,
    pub resumable_only: bool,
}

impl SessionFilter {
    pub fn matches(&self, record: &SessionRecord, clock: &ScopeClock) -> bool {
        if let Some(kind) = &self.agent {
            if !record.agent_kind.eq_ignore_ascii_case(kind) {
                return false;
            }
        }
        if let Some(section) = &self.section {
            if !same_path(&record.workspace_root, section) {
                return false;
            }
        }
        if self.resumable_only && !record.is_resumable() {
            return false;
        }
        if !self.scope.includes(record, clock) {
            return false;
        }
        matches_search(record, &self.search)
    }
}

/// Search over title, summary, cwd and session id (registry id prefix or agent session ref).
pub fn matches_search(record: &SessionRecord, search: &str) -> bool {
    let needle = search.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    let hay = |s: Option<&str>| s.is_some_and(|s| s.to_lowercase().contains(&needle));
    hay(record.title.as_deref())
        || hay(record.summary.as_deref())
        || hay(Some(&record.cwd))
        || hay(record.session_ref.as_deref())
        || record.id.to_lowercase().starts_with(&needle)
}

/// Windows path equality: case-insensitive, `\` = `/`, trailing separators ignored.
pub fn same_path(a: &str, b: &str) -> bool {
    let norm = |p: &str| p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    norm(a) == norm(b)
}

/// Title shown for a row: title, else summary, else agent kind.
pub fn display_title(record: &SessionRecord) -> String {
    record
        .title
        .as_deref()
        .or(record.summary.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&record.agent_kind)
        .to_string()
}

// ------------------------------------------------------------------ table

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortColumn {
    Agent,
    Title,
    Workspace,
    Branch,
    Started,
    #[default]
    LastActive,
    State,
    Resumable,
    Panel,
}

impl SortColumn {
    /// Columns in display order; `Panel` only when enabled.
    pub fn columns(show_panel: bool) -> Vec<SortColumn> {
        let mut cols = vec![
            Self::Agent,
            Self::Title,
            Self::Workspace,
            Self::Branch,
            Self::Started,
            Self::LastActive,
            Self::State,
            Self::Resumable,
        ];
        if show_panel {
            cols.push(Self::Panel);
        }
        cols
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Agent => "Agent",
            Self::Title => "Title",
            Self::Workspace => "Workspace",
            Self::Branch => "Branch",
            Self::Started => "Started",
            Self::LastActive => "Last active",
            Self::State => "State",
            Self::Resumable => "Resumable",
            Self::Panel => "Panel",
        }
    }

    /// Text columns sort A→Z first; time and flag columns newest/true first.
    pub fn default_ascending(self) -> bool {
        matches!(
            self,
            Self::Agent | Self::Title | Self::Workspace | Self::Branch | Self::State | Self::Panel
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortSpec {
    pub column: SortColumn,
    pub ascending: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self {
            column: SortColumn::LastActive,
            ascending: false,
        }
    }
}

impl SortSpec {
    /// Header click: the same column flips direction, another column starts at its default.
    pub fn clicked(self, column: SortColumn) -> Self {
        if self.column == column {
            Self {
                column,
                ascending: !self.ascending,
            }
        } else {
            Self {
                column,
                ascending: column.default_ascending(),
            }
        }
    }
}

fn state_label(state: AgentState) -> &'static str {
    match state {
        AgentState::Working => "working",
        AgentState::Blocked => "blocked",
        AgentState::Done => "done",
        AgentState::Idle => "idle",
        AgentState::Unknown => "unknown",
    }
}

fn cmp_text(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase())
}

fn cmp_f64(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

/// Open rows first, then `sort`, then most recently active, then id for stability.
pub fn compare_sessions(a: &SessionRecord, b: &SessionRecord, sort: SortSpec) -> Ordering {
    let open = b.is_open().cmp(&a.is_open());
    if open != Ordering::Equal {
        return open;
    }
    let by = match sort.column {
        SortColumn::Agent => cmp_text(&a.agent_kind, &b.agent_kind),
        SortColumn::Title => cmp_text(&display_title(a), &display_title(b)),
        SortColumn::Workspace => cmp_text(&a.workspace_name, &b.workspace_name),
        SortColumn::Branch => cmp_text(
            a.branch_last.as_deref().unwrap_or(""),
            b.branch_last.as_deref().unwrap_or(""),
        ),
        SortColumn::Started => cmp_f64(a.started_at, b.started_at),
        SortColumn::LastActive => cmp_f64(a.last_active_at, b.last_active_at),
        SortColumn::State => state_label(a.last_state).cmp(state_label(b.last_state)),
        SortColumn::Resumable => a.is_resumable().cmp(&b.is_resumable()),
        SortColumn::Panel => cmp_text(
            a.pane_public_id.as_deref().unwrap_or(""),
            b.pane_public_id.as_deref().unwrap_or(""),
        ),
    };
    let by = if sort.ascending { by } else { by.reverse() };
    by.then_with(|| cmp_f64(b.last_active_at, a.last_active_at))
        .then_with(|| a.id.cmp(&b.id))
}

/// Short relative time (`now`, `5m ago`, `3h ago`, `2d ago`).
pub fn relative_time(ts: f64, now: f64) -> String {
    let secs = (now - ts).max(0.0) as u64;
    match secs {
        0..=59 => "now".to_string(),
        60..=3_599 => format!("{}m ago", secs / 60),
        3_600..=86_399 => format!("{}h ago", secs / 3_600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

/// Cell text for `column` (the `Agent` cell's status dot is painted from `last_state`).
pub fn session_cell(record: &SessionRecord, column: SortColumn, clock: &ScopeClock) -> String {
    match column {
        SortColumn::Agent => record.agent_kind.clone(),
        SortColumn::Title => display_title(record),
        SortColumn::Workspace => record.workspace_name.clone(),
        SortColumn::Branch => record.branch_last.clone().unwrap_or_default(),
        SortColumn::Started => relative_time(record.started_at, clock.now),
        SortColumn::LastActive => relative_time(record.last_active_at, clock.now),
        SortColumn::State => {
            if record.is_open() {
                state_label(record.last_state).to_string()
            } else {
                "ended".to_string()
            }
        }
        SortColumn::Resumable => if record.is_resumable() { "yes" } else { "no" }.to_string(),
        SortColumn::Panel => record.pane_public_id.clone().unwrap_or_default(),
    }
}

/// Command line text for an argv (PowerShell quoting, the default pane shell).
pub fn command_text(argv: &[String]) -> String {
    format_command(argv, ShellQuotingStyle::PowerShell)
}

/// Bottom detail pane for the selected row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDetail {
    pub cwd: String,
    pub session_id: String,
    pub resume_command: Option<String>,
    pub launch_command: String,
    pub summary: Option<String>,
    pub panel: Option<String>,
}

impl SessionDetail {
    pub fn of(record: &SessionRecord) -> Self {
        Self {
            cwd: record.cwd.clone(),
            session_id: session_id_text(record),
            resume_command: record.resume_command.as_deref().map(command_text),
            launch_command: command_text(&record.launch_command),
            summary: record.summary.clone(),
            panel: record.pane_public_id.clone(),
        }
    }
}

/// The agent's own session id when captured, else the registry id.
pub fn session_id_text(record: &SessionRecord) -> String {
    record
        .session_ref
        .clone()
        .unwrap_or_else(|| record.id.clone())
}

// ------------------------------------------------------------------ slot pick

/// Empty grid slot the window was opened for (*Past session…*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickTarget {
    pub section_id: String,
    pub tab_id: String,
    /// 1-based slot number shown to the user.
    pub slot: usize,
    /// The window was opened only for this pick and closes once it resolves.
    pub close_after_pick: bool,
}

/// Why a row cannot fill a slot (tooltip text), `None` when it can.
pub fn pick_dim_reason(record: &SessionRecord) -> Option<String> {
    if record.is_open() {
        Some("Already open in a pane".to_string())
    } else if !record.is_resumable() {
        Some(format!(
            "Cannot resume {}: no session id captured",
            record.agent_kind
        ))
    } else {
        None
    }
}

/// One visible Sessions table row.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRow {
    pub record: SessionRecord,
    pub selected: bool,
    /// Pick mode only: why this row is dimmed and cannot be picked.
    pub dim_reason: Option<String>,
}

impl SessionRow {
    pub fn is_dimmed(&self) -> bool {
        self.dim_reason.is_some()
    }
}

// ------------------------------------------------------------------ menus

/// Right-click `HMENU` on a session row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMenuItem {
    ResumeInNewTab,
    ResumeSplitRight,
    FocusPane,
    CopyResumeCommand,
    CopySessionId,
    RevealFolder,
    Rename,
    Forget,
}

impl SessionMenuItem {
    pub const ALL: [SessionMenuItem; 8] = [
        Self::ResumeInNewTab,
        Self::ResumeSplitRight,
        Self::FocusPane,
        Self::CopyResumeCommand,
        Self::CopySessionId,
        Self::RevealFolder,
        Self::Rename,
        Self::Forget,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ResumeInNewTab => "Resume in New Tab",
            Self::ResumeSplitRight => "Resume Split Right",
            Self::FocusPane => "Focus Pane",
            Self::CopyResumeCommand => "Copy Resume Command",
            Self::CopySessionId => "Copy Session ID",
            Self::RevealFolder => "Reveal Folder in Explorer",
            Self::Rename => "Rename…",
            Self::Forget => "Forget",
        }
    }

    pub fn enabled_for(self, record: &SessionRecord) -> bool {
        match self {
            Self::ResumeInNewTab | Self::ResumeSplitRight => {
                !record.is_open() && record.is_resumable()
            }
            Self::FocusPane => record.is_open() && record.pane_public_id.is_some(),
            Self::CopyResumeCommand => record.resume_command.is_some(),
            Self::CopySessionId | Self::RevealFolder | Self::Rename | Self::Forget => true,
        }
    }
}

/// Header right-click menu: the single optional `Panel` column toggle.
pub const PANEL_COLUMN_MENU_LABEL: &str = "Panel";

/// Right-click menu on a Commands row; double-click is `InsertAtPrompt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandMenuItem {
    InsertAtPrompt,
    RunAgain,
    RunInNewTab,
    SaveAsCommand,
}

impl CommandMenuItem {
    pub const ALL: [CommandMenuItem; 4] = [
        Self::InsertAtPrompt,
        Self::RunAgain,
        Self::RunInNewTab,
        Self::SaveAsCommand,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::InsertAtPrompt => "Insert at Prompt",
            Self::RunAgain => "Run Again",
            Self::RunInNewTab => "Run in New Tab",
            Self::SaveAsCommand => "Save as Command…",
        }
    }
}

// ------------------------------------------------------------------ commands tab

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandColumn {
    Time,
    Session,
    Folder,
    Command,
    Exit,
    Duration,
}

impl CommandColumn {
    pub const ALL: [CommandColumn; 6] = [
        Self::Time,
        Self::Session,
        Self::Folder,
        Self::Command,
        Self::Exit,
        Self::Duration,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Time => "Time",
            Self::Session => "Session",
            Self::Folder => "Folder",
            Self::Command => "Command",
            Self::Exit => "Exit",
            Self::Duration => "Duration",
        }
    }
}

/// `1.2s`, `45s`, `3m 05s`; empty while running.
pub fn format_duration(secs: Option<f64>) -> String {
    match secs {
        None => String::new(),
        Some(s) if s < 10.0 => format!("{s:.1}s"),
        Some(s) if s < 60.0 => format!("{}s", s as u64),
        Some(s) => {
            let s = s as u64;
            format!("{}m {:02}s", s / 60, s % 60)
        }
    }
}

pub fn command_cell(
    row: &ShellCommandWithSession,
    column: CommandColumn,
    clock: &ScopeClock,
) -> String {
    let rec = &row.record;
    match column {
        CommandColumn::Time => relative_time(rec.started_at, clock.now),
        CommandColumn::Session => row
            .session_title
            .clone()
            .or_else(|| row.agent_kind.clone())
            .unwrap_or_else(|| rec.session_id.clone()),
        CommandColumn::Folder => rec.cwd.clone(),
        CommandColumn::Command => rec.command.clone(),
        CommandColumn::Exit => rec.exit_code.map(|c| c.to_string()).unwrap_or_default(),
        CommandColumn::Duration => format_duration(rec.duration_secs()),
    }
}

/// Commands tab: search (`command · output`) over the joined command log, newest first.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CommandsView {
    search: String,
    session_filter: Option<String>,
    commands: Vec<ShellCommandWithSession>,
    selected: Option<i64>,
}

impl CommandsView {
    pub fn search(&self) -> &str {
        &self.search
    }

    pub fn set_search(&mut self, text: impl Into<String>) {
        self.search = text.into();
    }

    /// Limits rows to one session (opened from a session's *Show commands*).
    pub fn session_filter(&self) -> Option<&str> {
        self.session_filter.as_deref()
    }

    pub fn set_session_filter(&mut self, session_id: Option<String>) {
        self.session_filter = session_id;
    }

    pub fn set_commands(&mut self, commands: Vec<ShellCommandWithSession>) {
        self.commands = commands;
    }

    /// Visible rows: matching the search and session filter, newest first.
    pub fn rows(&self) -> Vec<&ShellCommandWithSession> {
        let needle = self.search.trim().to_lowercase();
        let mut rows: Vec<&ShellCommandWithSession> = self
            .commands
            .iter()
            .filter(|c| {
                self.session_filter
                    .as_deref()
                    .is_none_or(|s| c.record.session_id == s)
            })
            .filter(|c| {
                needle.is_empty()
                    || c.record.command.to_lowercase().contains(&needle)
                    || c.record
                        .output
                        .as_deref()
                        .is_some_and(|o| o.to_lowercase().contains(&needle))
            })
            .collect();
        rows.sort_by(|a, b| {
            cmp_f64(b.record.started_at, a.record.started_at)
                .then_with(|| b.record.id.cmp(&a.record.id))
        });
        rows
    }

    pub fn select(&mut self, id: i64) {
        self.selected = Some(id);
    }

    /// Selected row, falling back to the newest visible row.
    pub fn selected(&self) -> Option<&ShellCommandWithSession> {
        let rows = self.rows();
        self.selected
            .and_then(|id| rows.iter().copied().find(|c| c.record.id == id))
            .or_else(|| rows.first().copied())
    }

    /// Monospaced output preview of the selection.
    pub fn output_preview(&self) -> Option<&str> {
        self.selected().and_then(|c| c.record.output.as_deref())
    }

    fn find(&self, id: i64) -> Option<&ShellCommandWithSession> {
        self.commands.iter().find(|c| c.record.id == id)
    }
}

/// First and one-past-last row index a virtualized table paints.
pub fn visible_row_range(
    scroll_offset: f32,
    row_height: f32,
    viewport: f32,
    total: usize,
) -> (usize, usize) {
    if row_height <= 0.0 || total == 0 {
        return (0, 0);
    }
    let first = ((scroll_offset.max(0.0) / row_height).floor() as usize).min(total);
    let count = (viewport.max(0.0) / row_height).ceil() as usize + 1;
    (first, (first + count).min(total))
}

// ------------------------------------------------------------------ intents / outcomes

/// Where a resumed session opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumePlacement {
    /// Enter / double-click: the session's own workspace.
    Workspace,
    NewTab,
    SplitRight,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SessionsIntent {
    SwitchTab(SessionsTab),
    SetSearch(String),
    SetAgentFilter(Option<String>),
    SetSectionFilter(Option<String>),
    SetScope(Scope),
    SetResumableOnly(bool),
    HeaderClick(SortColumn),
    /// Header right-click: toggles the `Panel` column.
    HeaderRightClick,
    Select(String),
    /// Enter on the selection.
    Enter,
    Escape,
    /// Double-click on a row.
    Activate(String),
    Menu {
        session_id: String,
        item: SessionMenuItem,
    },
    /// The user confirmed the Forget prompt.
    ConfirmForget(String),
    /// Pick banner `Cancel`.
    CancelPick,
    SetCommandSearch(String),
    SelectCommand(i64),
    /// Double-click on a command row.
    ActivateCommand(i64),
    CommandMenu {
        id: i64,
        item: CommandMenuItem,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum SessionsOutcome {
    None,
    /// Filters changed: reload rows from the registry.
    Reload,
    FocusPane {
        session_id: String,
        pane_id: String,
    },
    Resume {
        session_id: String,
        placement: ResumePlacement,
    },
    /// Pick mode: fill `target` with the session, then close the window when `close_window`.
    FillSlot {
        session_id: String,
        target: PickTarget,
        close_window: bool,
    },
    CopyText(String),
    RevealFolder(String),
    BeginRename {
        session_id: String,
        current: String,
    },
    ConfirmForget {
        session_id: String,
        prompt: String,
    },
    Forget {
        session_id: String,
    },
    /// Persist the `Panel` column toggle in `config.json`.
    PersistPanelColumn(bool),
    /// Pick mode left; close the window when it was opened only for the pick.
    PickCancelled {
        close_window: bool,
    },
    /// The row cannot be activated (shown in the banner).
    Blocked {
        reason: String,
    },
    /// A Commands tab action targeting the main window's focused pane.
    Command {
        item: CommandMenuItem,
        command: String,
        cwd: String,
        command_id: i64,
    },
}

/// The Sessions window state.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionsViewModel {
    tab: SessionsTab,
    filter: SessionFilter,
    /// The user's own resumable-only choice, restored when pick mode ends.
    user_resumable_only: bool,
    sort: SortSpec,
    show_panel: bool,
    pick: Option<PickTarget>,
    sessions: Vec<SessionRecord>,
    selected: Option<String>,
    commands: CommandsView,
}

impl Default for SessionsViewModel {
    fn default() -> Self {
        Self::new(false)
    }
}

impl SessionsViewModel {
    pub fn new(show_panel_column: bool) -> Self {
        Self {
            tab: SessionsTab::Sessions,
            filter: SessionFilter::default(),
            user_resumable_only: false,
            sort: SortSpec::default(),
            show_panel: show_panel_column,
            pick: None,
            sessions: Vec::new(),
            selected: None,
            commands: CommandsView::default(),
        }
    }

    pub fn from_config(cfg: &AppConfig) -> Self {
        Self::new(panel_column_visible(cfg))
    }

    /// Opened from a grid slot's *Past session…*: Sessions tab, resumable-only forced on.
    pub fn for_pick(target: PickTarget, show_panel_column: bool) -> Self {
        let mut vm = Self::new(show_panel_column);
        vm.enter_pick_mode(target);
        vm
    }

    pub fn tab(&self) -> SessionsTab {
        self.tab
    }

    pub fn filter(&self) -> &SessionFilter {
        &self.filter
    }

    pub fn sort(&self) -> SortSpec {
        self.sort
    }

    pub fn show_panel_column(&self) -> bool {
        self.show_panel
    }

    pub fn columns(&self) -> Vec<SortColumn> {
        SortColumn::columns(self.show_panel)
    }

    pub fn resumable_only(&self) -> bool {
        self.filter.resumable_only
    }

    pub fn pick_target(&self) -> Option<&PickTarget> {
        self.pick.as_ref()
    }

    pub fn is_picking(&self) -> bool {
        self.pick.is_some()
    }

    /// `Choose a session for slot N` while picking.
    pub fn pick_banner(&self) -> Option<String> {
        self.pick
            .as_ref()
            .map(|p| format!("Choose a session for slot {}", p.slot))
    }

    pub fn window_title(&self) -> &'static str {
        WINDOW_TITLE
    }

    pub fn enter_pick_mode(&mut self, target: PickTarget) {
        if self.pick.is_none() {
            self.user_resumable_only = self.filter.resumable_only;
        }
        self.tab = SessionsTab::Sessions;
        self.filter.resumable_only = true;
        self.pick = Some(target);
    }

    fn leave_pick_mode(&mut self) -> Option<PickTarget> {
        let target = self.pick.take()?;
        self.filter.resumable_only = self.user_resumable_only;
        Some(target)
    }

    /// Registry query for the current filters (rows are filtered again locally by `rows`).
    pub fn registry_query(&self, clock: &ScopeClock) -> SessionQuery {
        let text = self.filter.search.trim();
        SessionQuery {
            kinds: self
                .filter
                .agent
                .as_ref()
                .map(|k| std::iter::once(k.clone()).collect()),
            workspace_root: self.filter.section.clone(),
            since: self.filter.scope.since(clock),
            text: (!text.is_empty()).then(|| text.to_string()),
            only_open: self.filter.scope == Scope::Open,
            only_resumable: self.filter.resumable_only,
            limit: Some(SESSION_LOAD_LIMIT),
            offset: None,
        }
    }

    /// Registry rows from the latest load (the window reloads on `Reload` and registry changes).
    pub fn set_sessions(&mut self, sessions: Vec<SessionRecord>) {
        self.sessions = sessions;
    }

    pub fn commands(&self) -> &CommandsView {
        &self.commands
    }

    pub fn commands_mut(&mut self) -> &mut CommandsView {
        &mut self.commands
    }

    /// Visible rows: filtered, open first, then the header sort.
    pub fn rows(&self, clock: &ScopeClock) -> Vec<SessionRow> {
        let mut records: Vec<&SessionRecord> = self
            .sessions
            .iter()
            .filter(|r| self.filter.matches(r, clock))
            .collect();
        records.sort_by(|a, b| compare_sessions(a, b, self.sort));
        let selected = self.selected_id_in(&records);
        records
            .into_iter()
            .map(|r| SessionRow {
                selected: selected.as_deref() == Some(r.id.as_str()),
                dim_reason: if self.pick.is_some() {
                    pick_dim_reason(r)
                } else {
                    None
                },
                record: r.clone(),
            })
            .collect()
    }

    fn selected_id_in(&self, records: &[&SessionRecord]) -> Option<String> {
        self.selected
            .as_ref()
            .filter(|id| records.iter().any(|r| &r.id == *id))
            .cloned()
            .or_else(|| records.first().map(|r| r.id.clone()))
    }

    /// Selected record (falls back to the first visible row).
    pub fn selected(&self, clock: &ScopeClock) -> Option<SessionRecord> {
        self.rows(clock)
            .into_iter()
            .find(|r| r.selected)
            .map(|r| r.record)
    }

    pub fn detail(&self, clock: &ScopeClock) -> Option<SessionDetail> {
        self.selected(clock).as_ref().map(SessionDetail::of)
    }

    /// Agent filter choices: `shell` plus every kind in the loaded rows, sorted.
    pub fn agent_choices(&self) -> Vec<String> {
        let mut kinds: Vec<String> = self.sessions.iter().map(|r| r.agent_kind.clone()).collect();
        kinds.push(crate::registry::types::SHELL_KIND.to_string());
        kinds.sort();
        kinds.dedup();
        kinds
    }

    /// Section filter choices `(workspace_root, workspace_name)`, sorted by name.
    pub fn section_choices(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for r in &self.sessions {
            if r.workspace_root.is_empty()
                || out
                    .iter()
                    .any(|(root, _)| same_path(root, &r.workspace_root))
            {
                continue;
            }
            out.push((r.workspace_root.clone(), r.workspace_name.clone()));
        }
        out.sort_by(|a, b| cmp_text(&a.1, &b.1));
        out
    }

    fn record(&self, id: &str) -> Option<&SessionRecord> {
        self.sessions.iter().find(|r| r.id == id)
    }

    /// Enter / double-click: pick fills the slot; otherwise focus an open session or resume an
    /// ended one.
    fn activate(&mut self, id: &str) -> SessionsOutcome {
        let Some(record) = self.record(id).cloned() else {
            return SessionsOutcome::None;
        };
        self.selected = Some(record.id.clone());
        if self.pick.is_some() {
            if let Some(reason) = pick_dim_reason(&record) {
                return SessionsOutcome::Blocked { reason };
            }
            let target = self.leave_pick_mode().expect("pick mode");
            let close_window = target.close_after_pick;
            return SessionsOutcome::FillSlot {
                session_id: record.id,
                target,
                close_window,
            };
        }
        if record.is_open() {
            return match record.pane_public_id {
                Some(pane_id) => SessionsOutcome::FocusPane {
                    session_id: record.id,
                    pane_id,
                },
                None => SessionsOutcome::Blocked {
                    reason: "Session has no open pane".to_string(),
                },
            };
        }
        if !record.is_resumable() {
            return SessionsOutcome::Blocked {
                reason: format!(
                    "Cannot resume {}: no session id captured",
                    record.agent_kind
                ),
            };
        }
        SessionsOutcome::Resume {
            session_id: record.id,
            placement: ResumePlacement::Workspace,
        }
    }

    fn menu(&mut self, id: &str, item: SessionMenuItem) -> SessionsOutcome {
        let Some(record) = self.record(id).cloned() else {
            return SessionsOutcome::None;
        };
        if !item.enabled_for(&record) {
            return SessionsOutcome::None;
        }
        match item {
            SessionMenuItem::ResumeInNewTab => SessionsOutcome::Resume {
                session_id: record.id,
                placement: ResumePlacement::NewTab,
            },
            SessionMenuItem::ResumeSplitRight => SessionsOutcome::Resume {
                session_id: record.id,
                placement: ResumePlacement::SplitRight,
            },
            SessionMenuItem::FocusPane => SessionsOutcome::FocusPane {
                pane_id: record.pane_public_id.clone().unwrap_or_default(),
                session_id: record.id,
            },
            SessionMenuItem::CopyResumeCommand => SessionsOutcome::CopyText(
                record
                    .resume_command
                    .as_deref()
                    .map(command_text)
                    .unwrap_or_default(),
            ),
            SessionMenuItem::CopySessionId => SessionsOutcome::CopyText(session_id_text(&record)),
            SessionMenuItem::RevealFolder => SessionsOutcome::RevealFolder(record.cwd.clone()),
            SessionMenuItem::Rename => SessionsOutcome::BeginRename {
                current: display_title(&record),
                session_id: record.id,
            },
            SessionMenuItem::Forget => SessionsOutcome::ConfirmForget {
                prompt: format!(
                    "Forget session \"{}\" and its command log?",
                    display_title(&record)
                ),
                session_id: record.id,
            },
        }
    }

    fn command_action(&self, id: i64, item: CommandMenuItem) -> SessionsOutcome {
        match self.commands.find(id) {
            Some(c) => SessionsOutcome::Command {
                item,
                command: c.record.command.clone(),
                cwd: c.record.cwd.clone(),
                command_id: id,
            },
            None => SessionsOutcome::None,
        }
    }

    pub fn handle(&mut self, intent: SessionsIntent) -> SessionsOutcome {
        use SessionsIntent as I;
        match intent {
            I::SwitchTab(tab) => {
                if self.pick.is_some() && tab != SessionsTab::Sessions {
                    return SessionsOutcome::None;
                }
                self.tab = tab;
                SessionsOutcome::Reload
            }
            I::SetSearch(s) => {
                self.filter.search = s;
                SessionsOutcome::Reload
            }
            I::SetAgentFilter(a) => {
                self.filter.agent = a;
                SessionsOutcome::Reload
            }
            I::SetSectionFilter(s) => {
                self.filter.section = s;
                SessionsOutcome::Reload
            }
            I::SetScope(scope) => {
                self.filter.scope = scope;
                SessionsOutcome::Reload
            }
            I::SetResumableOnly(on) => {
                if self.pick.is_some() {
                    // Forced on while picking.
                    return SessionsOutcome::None;
                }
                self.filter.resumable_only = on;
                self.user_resumable_only = on;
                SessionsOutcome::Reload
            }
            I::HeaderClick(col) => {
                if col == SortColumn::Panel && !self.show_panel {
                    return SessionsOutcome::None;
                }
                self.sort = self.sort.clicked(col);
                SessionsOutcome::None
            }
            I::HeaderRightClick => {
                self.show_panel = !self.show_panel;
                if !self.show_panel && self.sort.column == SortColumn::Panel {
                    self.sort = SortSpec::default();
                }
                SessionsOutcome::PersistPanelColumn(self.show_panel)
            }
            I::Select(id) => {
                self.selected = Some(id);
                SessionsOutcome::None
            }
            I::Enter => match self.tab {
                SessionsTab::Sessions => match self.selected.clone() {
                    Some(id) => self.activate(&id),
                    None => SessionsOutcome::None,
                },
                SessionsTab::Commands => match self.commands.selected().map(|c| c.record.id) {
                    Some(id) => self.command_action(id, CommandMenuItem::InsertAtPrompt),
                    None => SessionsOutcome::None,
                },
            },
            I::Escape | I::CancelPick => match self.leave_pick_mode() {
                Some(target) => SessionsOutcome::PickCancelled {
                    close_window: target.close_after_pick,
                },
                None => SessionsOutcome::None,
            },
            I::Activate(id) => self.activate(&id),
            I::Menu { session_id, item } => self.menu(&session_id, item),
            I::ConfirmForget(id) => {
                if self.record(&id).is_none() {
                    return SessionsOutcome::None;
                }
                self.sessions.retain(|r| r.id != id);
                if self.selected.as_deref() == Some(id.as_str()) {
                    self.selected = None;
                }
                SessionsOutcome::Forget { session_id: id }
            }
            I::SetCommandSearch(s) => {
                self.commands.set_search(s);
                SessionsOutcome::Reload
            }
            I::SelectCommand(id) => {
                self.commands.select(id);
                SessionsOutcome::None
            }
            I::ActivateCommand(id) => {
                self.commands.select(id);
                self.command_action(id, CommandMenuItem::InsertAtPrompt)
            }
            I::CommandMenu { id, item } => self.command_action(id, item),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(id: &str, last: f64, open: bool, resumable: bool) -> SessionRecord {
        SessionRecord {
            id: id.into(),
            agent_kind: "claude".into(),
            session_ref: resumable.then(|| format!("ref-{id}")),
            resume_command: resumable.then(|| vec!["claude".into(), "--resume".into()]),
            launch_command: vec!["claude".into()],
            workspace_name: "w".into(),
            workspace_root: r"C:\w".into(),
            repo_root: None,
            branch_start: None,
            branch_last: None,
            cwd: r"C:\w".into(),
            pane_public_id: open.then(|| format!("p-{id}")),
            title: Some(format!("t-{id}")),
            summary: None,
            started_at: last - 10.0,
            last_active_at: last,
            ended_at: (!open).then_some(last),
            last_state: AgentState::Idle,
            end_reason: None,
            times_resumed: 0,
            resumed_at: None,
            logging_disabled: false,
        }
    }

    const NOW: f64 = 100.0 * DAY_SECS;

    fn clock() -> ScopeClock {
        ScopeClock::new(NOW, NOW - 3_600.0)
    }

    #[test]
    fn default_scope_is_seven_days_and_open_rows_sort_first() {
        let mut vm = SessionsViewModel::default();
        vm.set_sessions(vec![
            rec("old", NOW - 8.0 * DAY_SECS, false, true),
            rec("ended", NOW - 60.0, false, true),
            rec("open", NOW - 3.0 * DAY_SECS, true, false),
        ]);
        let ids: Vec<_> = vm.rows(&clock()).into_iter().map(|r| r.record.id).collect();
        assert_eq!(ids, ["open", "ended"]);
        vm.handle(SessionsIntent::SetScope(Scope::All));
        assert_eq!(vm.rows(&clock()).len(), 3);
    }

    #[test]
    fn pick_mode_forces_resumable_only_dims_and_fills() {
        let target = PickTarget {
            section_id: "s".into(),
            tab_id: "t".into(),
            slot: 2,
            close_after_pick: true,
        };
        let mut vm = SessionsViewModel::for_pick(target.clone(), false);
        vm.set_sessions(vec![
            rec("a", NOW - 60.0, false, true),
            rec("b", NOW - 30.0, false, false),
        ]);
        assert!(vm.resumable_only());
        assert_eq!(
            vm.pick_banner().as_deref(),
            Some("Choose a session for slot 2")
        );
        assert_eq!(
            vm.handle(SessionsIntent::SetResumableOnly(false)),
            SessionsOutcome::None
        );
        let rows = vm.rows(&clock());
        assert_eq!(rows.len(), 1);
        assert!(pick_dim_reason(&rec("b", 0.0, false, false)).is_some());
        assert_eq!(
            vm.handle(SessionsIntent::Activate("a".into())),
            SessionsOutcome::FillSlot {
                session_id: "a".into(),
                target,
                close_window: true
            }
        );
        assert!(!vm.is_picking());
    }

    #[test]
    fn panel_column_persists_through_config() {
        let mut cfg = AppConfig::default();
        assert!(!panel_column_visible(&cfg));
        let mut vm = SessionsViewModel::from_config(&cfg);
        assert_eq!(
            vm.handle(SessionsIntent::HeaderRightClick),
            SessionsOutcome::PersistPanelColumn(true)
        );
        set_panel_column_visible(&mut cfg, true);
        let json = serde_json::to_value(&cfg).unwrap();
        let back: AppConfig = serde_json::from_value(json).unwrap();
        assert!(SessionsViewModel::from_config(&back)
            .columns()
            .contains(&SortColumn::Panel));
    }
}
