//! Pure-Rust view model for the native Sessions window (spec 10 §2, `Ctrl+Alt+H`).
//!
//! The window (`atlasterm-app::sessions_window`) loads rows from `SessionRegistry` /
//! `CommandLogStore`, passes them to [`SessionsView::rows`] / [`CommandsView::rows`], forwards
//! toolbar and header input to the setters and acts on the returned [`SessionAction`] /
//! [`PickOutcome`]. Filtering, sorting, slot-pick rules and the Commands tab ordering all live
//! here so they are tested headlessly. Time is injected through [`TimeContext`]; nothing here
//! reads the system clock.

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
    pub fn since(self, time: &TimeContext) -> Option<f64> {
        match self {
            Self::Open | Self::All => None,
            Self::Today => Some(time.start_of_today),
            Self::SevenDays => Some(time.now - 7.0 * DAY_SECS),
            Self::ThirtyDays => Some(time.now - 30.0 * DAY_SECS),
        }
    }

    /// Whether `record` falls inside this scope.
    pub fn includes(self, record: &SessionRecord, time: &TimeContext) -> bool {
        match self {
            Self::Open => record.is_open(),
            _ => self.since(time).is_none_or(|t| record.last_active_at >= t),
        }
    }
}

/// Injected time for scope filters and relative timestamps (Unix seconds).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeContext {
    pub now: f64,
    /// Local midnight of the current day.
    pub start_of_today: f64,
}

impl TimeContext {
    pub fn new(now: f64, start_of_today: f64) -> Self {
        Self {
            now,
            start_of_today,
        }
    }

    /// The current wall-clock context (used by the Sessions window; tests build fixed ones).
    pub fn local_now() -> Self {
        let now = chrono::Local::now();
        let midnight = now
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .and_then(|m| m.and_local_timezone(chrono::Local).earliest())
            .map(|m| m.timestamp() as f64)
            .unwrap_or_else(|| now.timestamp() as f64);
        Self::new(now.timestamp_millis() as f64 / 1000.0, midnight)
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
    pub fn matches(&self, record: &SessionRecord, time: &TimeContext) -> bool {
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
        if !self.scope.includes(record, time) {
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
pub enum Column {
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

impl Column {
    /// Columns in display order; `Panel` only when enabled.
    pub fn columns(show_panel: bool) -> Vec<Column> {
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortSpec {
    pub column: Column,
    pub ascending: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self {
            column: Column::LastActive,
            ascending: false,
        }
    }
}

impl SortSpec {
    /// Header click: the same column flips direction, another column starts ascending.
    pub fn clicked(self, column: Column) -> Self {
        if self.column == column {
            Self {
                column,
                ascending: !self.ascending,
            }
        } else {
            Self {
                column,
                ascending: true,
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
        Column::Agent => cmp_text(&a.agent_kind, &b.agent_kind),
        Column::Title => cmp_text(&display_title(a), &display_title(b)),
        Column::Workspace => cmp_text(&a.workspace_name, &b.workspace_name),
        Column::Branch => cmp_text(
            a.branch_last.as_deref().unwrap_or(""),
            b.branch_last.as_deref().unwrap_or(""),
        ),
        Column::Started => cmp_f64(a.started_at, b.started_at),
        Column::LastActive => cmp_f64(a.last_active_at, b.last_active_at),
        Column::State => state_label(a.last_state).cmp(state_label(b.last_state)),
        Column::Resumable => a.is_resumable().cmp(&b.is_resumable()),
        Column::Panel => cmp_text(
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
pub fn session_cell(record: &SessionRecord, column: Column, time: &TimeContext) -> String {
    match column {
        Column::Agent => record.agent_kind.clone(),
        Column::Title => display_title(record),
        Column::Workspace => record.workspace_name.clone(),
        Column::Branch => record.branch_last.clone().unwrap_or_default(),
        Column::Started => relative_time(record.started_at, time.now),
        Column::LastActive => relative_time(record.last_active_at, time.now),
        Column::State => {
            if record.is_open() {
                state_label(record.last_state).to_string()
            } else {
                "ended".to_string()
            }
        }
        Column::Resumable => if record.is_resumable() { "yes" } else { "no" }.to_string(),
        Column::Panel => record.pane_public_id.clone().unwrap_or_default(),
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

/// What picking `record` for an empty grid slot does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickDecision {
    /// Ended and resumable: resume it into the slot.
    Resume,
    /// Open in a pane: move that pane into the slot (the process keeps running).
    Move { pane_id: String },
    /// Cannot fill the slot; the reason is the dimmed row's tooltip.
    Refuse(String),
}

/// Slot-pick rule: ended + resumable resumes, open with a pane moves, anything else is refused.
pub fn pick_decision(record: &SessionRecord) -> PickDecision {
    if record.is_open() {
        return match &record.pane_public_id {
            Some(pane_id) => PickDecision::Move {
                pane_id: pane_id.clone(),
            },
            None => PickDecision::Refuse("Session has no open pane".to_string()),
        };
    }
    if record.is_resumable() {
        PickDecision::Resume
    } else {
        PickDecision::Refuse(not_resumable_reason(record))
    }
}

fn not_resumable_reason(record: &SessionRecord) -> String {
    format!(
        "Not resumable: {} did not report a session id",
        record.agent_kind
    )
}

/// Empty grid slot the window is picking for (*Past session…*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickTarget {
    /// 0-based grid slot index (the banner shows `slot + 1`).
    pub slot: usize,
    /// The window was opened only for this pick and closes once it resolves.
    pub close_after_pick: bool,
}

/// Result of [`SessionsView::pick`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickOutcome {
    /// Fill `slot` with the session, then close the window when `close_window`.
    Fill {
        slot: usize,
        session_id: String,
        close_window: bool,
        decision: PickDecision,
    },
    /// The row cannot fill the slot; pick mode stays active.
    Refused { reason: String },
    /// Not in pick mode.
    NotPicking,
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

// ------------------------------------------------------------------ view

/// Where a resumed session opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumePlacement {
    /// Enter / double-click: the session's own workspace.
    Workspace,
    NewTab,
    SplitRight,
}

/// What the window does after Enter, double-click or a row menu item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAction {
    None,
    FocusPane {
        session_id: String,
        pane_id: String,
    },
    Resume {
        session_id: String,
        placement: ResumePlacement,
    },
    /// Pick mode: the activation was a pick.
    Pick(PickOutcome),
    CopyText(String),
    RevealFolder(String),
    BeginRename {
        session_id: String,
        current: String,
    },
    /// Ask before forgetting; on confirm, remove the registry row (transcripts stay on disk).
    ConfirmForget {
        session_id: String,
        prompt: String,
    },
    /// The row cannot be activated (shown in the status line).
    Blocked {
        reason: String,
    },
}

/// The Sessions tab state: filters, sort, Panel column, selection and slot-pick mode.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SessionsView {
    filter: SessionFilter,
    /// The user's own resumable-only choice, restored when pick mode ends.
    user_resumable_only: bool,
    sort: SortSpec,
    show_panel: bool,
    pick: Option<PickTarget>,
    selected: Option<String>,
}

impl SessionsView {
    /// Scope 7 days, resumable-only off, Panel column hidden.
    pub fn new() -> Self {
        Self::default()
    }

    /// Restores the persisted Panel column choice.
    pub fn from_config(cfg: &AppConfig) -> Self {
        Self {
            show_panel: panel_column_visible(cfg),
            ..Self::default()
        }
    }

    /// Persists the Panel column choice; run inside `ConfigStore::update`.
    pub fn apply_to(&self, cfg: &mut AppConfig) {
        set_panel_column_visible(cfg, self.show_panel);
    }

    pub fn filter(&self) -> &SessionFilter {
        &self.filter
    }

    pub fn set_search(&mut self, text: impl Into<String>) {
        self.filter.search = text.into();
    }

    pub fn set_agent_filter(&mut self, kind: Option<String>) {
        self.filter.agent = kind;
    }

    pub fn set_section_filter(&mut self, root: Option<String>) {
        self.filter.section = root;
    }

    pub fn set_scope(&mut self, scope: Scope) {
        self.filter.scope = scope;
    }

    pub fn scope(&self) -> Scope {
        self.filter.scope
    }

    /// Ignored while picking (resumable-only is forced on).
    pub fn set_resumable_only(&mut self, on: bool) {
        self.user_resumable_only = on;
        if self.pick.is_none() {
            self.filter.resumable_only = on;
        }
    }

    pub fn resumable_only(&self) -> bool {
        self.filter.resumable_only
    }

    pub fn sort(&self) -> SortSpec {
        self.sort
    }

    /// Header click: a new column sorts ascending, the same column again flips direction.
    pub fn click_header(&mut self, column: Column) {
        if column == Column::Panel && !self.show_panel {
            return;
        }
        self.sort = self.sort.clicked(column);
    }

    /// Header right-click: shows or hides the Panel column.
    pub fn toggle_panel_column(&mut self) {
        self.show_panel = !self.show_panel;
        if !self.show_panel && self.sort.column == Column::Panel {
            self.sort = SortSpec::default();
        }
    }

    pub fn panel_column_visible(&self) -> bool {
        self.show_panel
    }

    pub fn columns(&self) -> Vec<Column> {
        Column::columns(self.show_panel)
    }

    pub fn select(&mut self, session_id: impl Into<String>) {
        self.selected = Some(session_id.into());
    }

    /// Registry query for the current filters (rows are filtered again locally by `rows`).
    pub fn registry_query(&self, time: &TimeContext) -> SessionQuery {
        let text = self.filter.search.trim();
        SessionQuery {
            kinds: self
                .filter
                .agent
                .as_ref()
                .map(|k| std::iter::once(k.clone()).collect()),
            workspace_root: self.filter.section.clone(),
            since: self.filter.scope.since(time),
            text: (!text.is_empty()).then(|| text.to_string()),
            only_open: self.filter.scope == Scope::Open,
            only_resumable: self.filter.resumable_only,
            limit: Some(SESSION_LOAD_LIMIT),
            offset: None,
        }
    }

    /// Visible rows: filtered, open first, then the header sort; dimmed while picking.
    pub fn rows(&self, records: &[SessionRecord], time: &TimeContext) -> Vec<SessionRow> {
        let mut visible: Vec<&SessionRecord> = records
            .iter()
            .filter(|r| self.filter.matches(r, time))
            .collect();
        visible.sort_by(|a, b| compare_sessions(a, b, self.sort));
        let selected = self
            .selected
            .as_ref()
            .filter(|id| visible.iter().any(|r| &r.id == *id))
            .cloned()
            .or_else(|| visible.first().map(|r| r.id.clone()));
        visible
            .into_iter()
            .map(|r| SessionRow {
                selected: selected.as_deref() == Some(r.id.as_str()),
                dim_reason: match (&self.pick, pick_decision(r)) {
                    (Some(_), PickDecision::Refuse(reason)) => Some(reason),
                    _ => None,
                },
                record: r.clone(),
            })
            .collect()
    }

    /// Selected row's detail pane (falls back to the first visible row).
    pub fn detail(&self, records: &[SessionRecord], time: &TimeContext) -> Option<SessionDetail> {
        self.rows(records, time)
            .into_iter()
            .find(|r| r.selected)
            .map(|r| SessionDetail::of(&r.record))
    }

    // -------------------------------------------------------------- slot pick

    /// Opened from a grid slot's *Past session…*; `slot` is 0-based.
    pub fn begin_slot_pick(&mut self, slot: usize, opened_for_pick: bool) {
        self.pick = Some(PickTarget {
            slot,
            close_after_pick: opened_for_pick,
        });
        self.filter.resumable_only = true;
    }

    /// Pick banner `Cancel` / Esc. Returns the target that was pending, if any.
    pub fn cancel_pick(&mut self) -> Option<PickTarget> {
        let target = self.pick.take()?;
        self.filter.resumable_only = self.user_resumable_only;
        Some(target)
    }

    pub fn is_picking(&self) -> bool {
        self.pick.is_some()
    }

    pub fn pick_target(&self) -> Option<PickTarget> {
        self.pick
    }

    /// `Choose a session for slot N` while picking.
    pub fn pick_banner(&self) -> Option<String> {
        self.pick
            .map(|p| format!("Choose a session for slot {}", p.slot + 1))
    }

    /// Picks `record` for the pending slot; a fill ends pick mode, a refusal keeps it.
    pub fn pick(&mut self, record: &SessionRecord) -> PickOutcome {
        let Some(target) = self.pick else {
            return PickOutcome::NotPicking;
        };
        match pick_decision(record) {
            PickDecision::Refuse(reason) => PickOutcome::Refused { reason },
            decision => {
                self.cancel_pick();
                PickOutcome::Fill {
                    slot: target.slot,
                    session_id: record.id.clone(),
                    close_window: target.close_after_pick,
                    decision,
                }
            }
        }
    }

    // -------------------------------------------------------------- activation

    /// Enter / double-click: a pick while picking; otherwise focus an open session or resume an
    /// ended one.
    pub fn activate(&mut self, record: &SessionRecord) -> SessionAction {
        self.selected = Some(record.id.clone());
        if self.pick.is_some() {
            return SessionAction::Pick(self.pick(record));
        }
        match pick_decision(record) {
            PickDecision::Move { pane_id } => SessionAction::FocusPane {
                session_id: record.id.clone(),
                pane_id,
            },
            PickDecision::Resume => SessionAction::Resume {
                session_id: record.id.clone(),
                placement: ResumePlacement::Workspace,
            },
            PickDecision::Refuse(reason) => SessionAction::Blocked { reason },
        }
    }

    /// Row right-click menu item.
    pub fn menu_action(&mut self, record: &SessionRecord, item: SessionMenuItem) -> SessionAction {
        if !item.enabled_for(record) {
            return SessionAction::None;
        }
        let session_id = record.id.clone();
        match item {
            SessionMenuItem::ResumeInNewTab => SessionAction::Resume {
                session_id,
                placement: ResumePlacement::NewTab,
            },
            SessionMenuItem::ResumeSplitRight => SessionAction::Resume {
                session_id,
                placement: ResumePlacement::SplitRight,
            },
            SessionMenuItem::FocusPane => SessionAction::FocusPane {
                session_id,
                pane_id: record.pane_public_id.clone().unwrap_or_default(),
            },
            SessionMenuItem::CopyResumeCommand => SessionAction::CopyText(
                record
                    .resume_command
                    .as_deref()
                    .map(command_text)
                    .unwrap_or_default(),
            ),
            SessionMenuItem::CopySessionId => SessionAction::CopyText(session_id_text(record)),
            SessionMenuItem::RevealFolder => SessionAction::RevealFolder(record.cwd.clone()),
            SessionMenuItem::Rename => SessionAction::BeginRename {
                session_id,
                current: display_title(record),
            },
            SessionMenuItem::Forget => SessionAction::ConfirmForget {
                session_id,
                prompt: format!(
                    "Forget session \"{}\" and its command log?",
                    display_title(record)
                ),
            },
        }
    }
}

/// Agent filter choices: `shell` plus every kind in `records`, sorted.
pub fn agent_choices(records: &[SessionRecord]) -> Vec<String> {
    let mut kinds: Vec<String> = records.iter().map(|r| r.agent_kind.clone()).collect();
    kinds.push(crate::registry::types::SHELL_KIND.to_string());
    kinds.sort();
    kinds.dedup();
    kinds
}

/// Section filter choices `(workspace_root, workspace_name)`, sorted by name.
pub fn section_choices(records: &[SessionRecord]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for r in records {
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
    time: &TimeContext,
) -> String {
    let rec = &row.record;
    match column {
        CommandColumn::Time => relative_time(rec.started_at, time.now),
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

    /// Visible rows: matching the search (command text or output, case-insensitive) and the
    /// session filter, newest first.
    pub fn rows<'a>(
        &self,
        commands: &'a [ShellCommandWithSession],
    ) -> Vec<&'a ShellCommandWithSession> {
        let needle = self.search.trim().to_lowercase();
        let mut rows: Vec<&ShellCommandWithSession> = commands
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
    pub fn selected<'a>(
        &self,
        commands: &'a [ShellCommandWithSession],
    ) -> Option<&'a ShellCommandWithSession> {
        let rows = self.rows(commands);
        self.selected
            .and_then(|id| rows.iter().copied().find(|c| c.record.id == id))
            .or_else(|| rows.first().copied())
    }

    /// Monospaced output preview of the selection.
    pub fn output_preview<'a>(&self, commands: &'a [ShellCommandWithSession]) -> Option<&'a str> {
        self.selected(commands)
            .and_then(|c| c.record.output.as_deref())
    }
}

/// A Commands tab action (double-click is `InsertAtPrompt`) targeting the main window's
/// focused pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandAction {
    pub item: CommandMenuItem,
    pub command: String,
    pub cwd: String,
    pub command_id: i64,
}

impl CommandAction {
    pub fn of(row: &ShellCommandWithSession, item: CommandMenuItem) -> Self {
        Self {
            item,
            command: row.record.command.clone(),
            cwd: row.record.cwd.clone(),
            command_id: row.record.id,
        }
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

    fn time() -> TimeContext {
        TimeContext::new(NOW, NOW - 3_600.0)
    }

    #[test]
    fn activation_focuses_open_resumes_ended_and_blocks_unresumable() {
        let mut view = SessionsView::new();
        assert!(matches!(
            view.activate(&rec("o", NOW, true, true)),
            SessionAction::FocusPane { .. }
        ));
        assert!(matches!(
            view.activate(&rec("e", NOW, false, true)),
            SessionAction::Resume {
                placement: ResumePlacement::Workspace,
                ..
            }
        ));
        assert!(matches!(
            view.activate(&rec("n", NOW, false, false)),
            SessionAction::Blocked { .. }
        ));
    }

    #[test]
    fn activation_while_picking_is_a_pick() {
        let mut view = SessionsView::new();
        view.begin_slot_pick(0, true);
        let action = view.activate(&rec("e", NOW, false, true));
        assert!(matches!(
            action,
            SessionAction::Pick(PickOutcome::Fill {
                close_window: true,
                ..
            })
        ));
        assert!(!view.is_picking());
    }

    #[test]
    fn detail_follows_selection_and_falls_back_to_first_row() {
        let records = vec![
            rec("a", NOW - 60.0, false, true),
            rec("b", NOW - 30.0, false, true),
        ];
        let mut view = SessionsView::new();
        assert_eq!(view.detail(&records, &time()).unwrap().session_id, "ref-b");
        view.select("a");
        assert_eq!(view.detail(&records, &time()).unwrap().session_id, "ref-a");
    }
}
