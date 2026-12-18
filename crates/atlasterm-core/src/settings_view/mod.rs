//! Pure-Rust view model for the native Settings window (spec 10 §3, `Ctrl+,`).
//!
//! Every control maps to one [`SettingChange`], which names its `config.json` key and applies
//! itself to an [`AppConfig`]. The window (`atlasterm-app::settings_window`) forwards input as
//! [`SettingsIntent`]s; a [`SettingsOutcome::Patch`] is written through
//! `ConfigStore::update(|c| change.apply_to(c))` right away and the main window is woken so it
//! applies live. Buttons that need the OS (folder pickers, installers, update checks) come back
//! as [`SettingsAction`]s for the shell to run.

use crate::command_log::types::OUTPUT_LIMIT_CHOICES_KB;
use crate::command_log::IntegrationShellKind;
use crate::config::{
    AppClipboardWrite, AppConfig, ClipboardTarget, RightClickAction, MAX_FONT_SIZE, MIN_FONT_SIZE,
    SESSION_HISTORY_CHOICES,
};
use crate::integrations::installer::{IntegrationMechanism, IntegrationStatus};
use crate::notify::{NotificationStyle, MAX_DELAY_MS};
use crate::theme::custom::CustomTheme;
use crate::theme::{AppearanceMode, RESERVED_THEME_IDS};

pub mod shortcuts;

pub use shortcuts::{
    shortcut_rows, Chord, ShortcutEntry, ShortcutRow, SHORTCUTS, SHORTCUT_COLUMNS,
};

pub const WINDOW_TITLE: &str = "AtlasTerm — Settings";
pub const WINDOW_WIDTH: u32 = 760;
pub const WINDOW_HEIGHT: u32 = 520;

pub const CLEAR_HISTORY_CONFIRM_TEXT: &str =
    "Remove all ended sessions from history? Running sessions are kept.";

// ------------------------------------------------------------------ tabs

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Mouse,
    Notifications,
    Agents,
    Shortcuts,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 5] = [
        Self::General,
        Self::Mouse,
        Self::Notifications,
        Self::Agents,
        Self::Shortcuts,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Mouse => "Mouse",
            Self::Notifications => "Notifications",
            Self::Agents => "Agents",
            Self::Shortcuts => "Shortcuts",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Mouse => "mouse",
            Self::Notifications => "notifications",
            Self::Agents => "agents",
            Self::Shortcuts => "shortcuts",
        }
    }

    /// Tab id from a request (`tray`, `atlas settings --tab`); unknown ids are General.
    pub fn parse(raw: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|t| t.id().eq_ignore_ascii_case(raw.trim()))
            .unwrap_or_default()
    }
}

// ------------------------------------------------------------------ option lists

/// A picker option: the config value and its label.
pub type Choice<T> = (T, String);

fn opt<T>(value: T, label: &str) -> Choice<T> {
    (value, label.to_string())
}

pub fn appearance_choices() -> Vec<Choice<AppearanceMode>> {
    vec![
        opt(AppearanceMode::System, "System"),
        opt(AppearanceMode::Light, "Light"),
        opt(AppearanceMode::Dark, "Dark"),
    ]
}

/// One terminal theme picker entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeChoice {
    pub id: String,
    pub label: String,
}

/// `Match appearance`, `Atlas Dark`, `Atlas Light`, then custom themes in order (reserved ids and
/// duplicates skipped), labelled with the theme's own name.
pub fn theme_choices(custom: &[CustomTheme]) -> Vec<ThemeChoice> {
    let choice = |id: &str, label: &str| ThemeChoice {
        id: id.to_string(),
        label: label.to_string(),
    };
    let mut out = vec![
        choice("match", "Match appearance"),
        choice("atlas-dark", "Atlas Dark"),
        choice("atlas-light", "Atlas Light"),
    ];
    for theme in custom {
        let id = theme.id.trim();
        if id.is_empty()
            || RESERVED_THEME_IDS
                .iter()
                .any(|r| r.eq_ignore_ascii_case(id))
            || out.iter().any(|o| o.id.eq_ignore_ascii_case(id))
        {
            continue;
        }
        let name = theme.theme.name.trim();
        out.push(choice(id, if name.is_empty() { id } else { name }));
    }
    out
}

/// `8 KB` / `32 KB` / `128 KB`.
pub fn output_limit_choices() -> Vec<Choice<usize>> {
    OUTPUT_LIMIT_CHOICES_KB
        .iter()
        .map(|kb| (*kb, format!("{kb} KB")))
        .collect()
}

/// `30 days` / `90 days` / `365 days` / `Forever` (`0`).
pub fn history_choices() -> Vec<Choice<u32>> {
    let mut days: Vec<u32> = SESSION_HISTORY_CHOICES
        .iter()
        .copied()
        .filter(|d| *d != 0)
        .collect();
    days.sort_unstable();
    let mut out: Vec<_> = days.into_iter().map(|d| (d, format!("{d} days"))).collect();
    out.push(opt(0, "Forever"));
    out
}

pub fn clipboard_target_choices() -> Vec<Choice<ClipboardTarget>> {
    vec![
        opt(ClipboardTarget::Off, "Off"),
        opt(ClipboardTarget::SelectionBuffer, "Selection buffer"),
        opt(ClipboardTarget::Clipboard, "Clipboard"),
    ]
}

pub fn right_click_choices() -> Vec<Choice<RightClickAction>> {
    vec![
        opt(RightClickAction::ContextMenu, "Menu"),
        opt(RightClickAction::Paste, "Paste"),
    ]
}

pub fn app_clipboard_write_choices() -> Vec<Choice<AppClipboardWrite>> {
    vec![
        opt(AppClipboardWrite::Ask, "Ask"),
        opt(AppClipboardWrite::Always, "Always"),
        opt(AppClipboardWrite::Never, "Never"),
    ]
}

pub fn notification_style_choices() -> Vec<Choice<NotificationStyle>> {
    vec![
        opt(NotificationStyle::Auto, "Auto"),
        opt(NotificationStyle::ToastOnly, "In-app Toast"),
        opt(NotificationStyle::SystemOnly, "Windows Toast"),
        opt(NotificationStyle::Both, "Both"),
        opt(NotificationStyle::Off, "Off"),
    ]
}

/// Shell-integration snippet tabs (`Show snippet`).
pub fn snippet_choices() -> Vec<Choice<IntegrationShellKind>> {
    vec![
        opt(IntegrationShellKind::PowerShell, "PowerShell"),
        opt(IntegrationShellKind::Bash, "Bash"),
        opt(IntegrationShellKind::Zsh, "Zsh"),
        opt(IntegrationShellKind::Fish, "Fish"),
    ]
}

/// Font size after a `-` / `+` stepper press, clamped to `MIN_FONT_SIZE..=MAX_FONT_SIZE`.
pub fn font_size_step(current: u16, delta: i32) -> u16 {
    clamp_font_size(i64::from(current) + i64::from(delta))
}

pub fn clamp_font_size(size: i64) -> u16 {
    size.clamp(i64::from(MIN_FONT_SIZE), i64::from(MAX_FONT_SIZE)) as u16
}

/// Whether `agent` is in the muted list (case-insensitive).
pub fn is_agent_muted(list: &[String], agent: &str) -> bool {
    list.iter().any(|e| e.eq_ignore_ascii_case(agent))
}

// ------------------------------------------------------------------ changes

/// One control change, mapped to exactly one `config.json` key.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingChange {
    // General
    GroupSessionsByFolder(bool),
    NameNewSessions(bool),
    KeepRunningInTray(bool),
    /// `None` is *Reset to Home*.
    DefaultFolder(Option<String>),
    DefaultShellId(Option<String>),
    Appearance(AppearanceMode),
    TerminalTheme(String),
    FontFamily(String),
    /// Clamped to `MIN_FONT_SIZE..=MAX_FONT_SIZE` when applied.
    FontSize(u16),
    ShellIntegration(bool),
    LogCommandOutput(bool),
    /// Snapped to the 8/32/128 KB choices when applied.
    CommandOutputLimitKb(usize),
    /// Snapped to 30/90/365/Forever(0) when applied.
    SessionHistoryDays(u32),
    UpdateAutomaticallyCheck(bool),
    // Mouse
    ReportMouseToApps(bool),
    CopyOnSelect(ClipboardTarget),
    MiddleClickPaste(ClipboardTarget),
    RightClick(RightClickAction),
    AllowAppClipboardWrite(AppClipboardWrite),
    WarnOnMultilinePaste(bool),
    // Notifications
    NotifyBlocked(bool),
    NotifyDone(bool),
    NotificationStyle(NotificationStyle),
    /// Clamped to `0..=MAX_DELAY_MS` when applied.
    NotifyDelayMs(u64),
    SoundEnabled(bool),
    SoundMutedAgent {
        kind: String,
        muted: bool,
    },
    // Agents
    /// Empty argv clears the override (`apply_to` removes the `agent_launch_overrides` entry).
    LaunchOverride {
        kind: String,
        argv: Vec<String>,
    },
}

impl SettingChange {
    /// The `config.json` key this change writes (nested keys use `parent.child`).
    pub fn key(&self) -> &'static str {
        use SettingChange::*;
        match self {
            GroupSessionsByFolder(_) => "group_sessions_by_folder",
            NameNewSessions(_) => "name_new_sessions",
            KeepRunningInTray(_) => "keep_running_in_tray",
            DefaultFolder(_) => "default_folder",
            DefaultShellId(_) => "default_shell_id",
            Appearance(_) => "appearance",
            TerminalTheme(_) => "terminal_theme",
            FontFamily(_) => "font_family",
            FontSize(_) => "font_size",
            ShellIntegration(_) => "shell_integration",
            LogCommandOutput(_) => "log_command_output",
            CommandOutputLimitKb(_) => "command_output_limit_kb",
            SessionHistoryDays(_) => "session_history_days",
            UpdateAutomaticallyCheck(_) => "update_automatically_check",
            ReportMouseToApps(_) => "mouse.report_mouse_to_apps",
            CopyOnSelect(_) => "mouse.copy_on_select",
            MiddleClickPaste(_) => "mouse.middle_click_paste",
            RightClick(_) => "mouse.right_click",
            AllowAppClipboardWrite(_) => "mouse.allow_app_clipboard_write",
            WarnOnMultilinePaste(_) => "mouse.warn_on_multiline_paste",
            NotifyBlocked(_) => "notify_blocked",
            NotifyDone(_) => "notify_done",
            NotificationStyle(_) => "notification_style",
            NotifyDelayMs(_) => "notify_delay_ms",
            SoundEnabled(_) => "sound_enabled",
            SoundMutedAgent { .. } => "sound_muted_agents",
            LaunchOverride { .. } => "agent_launch_overrides",
        }
    }

    /// The tab whose control produces this change.
    pub fn tab(&self) -> SettingsTab {
        use SettingChange::*;
        match self {
            ReportMouseToApps(_)
            | CopyOnSelect(_)
            | MiddleClickPaste(_)
            | RightClick(_)
            | AllowAppClipboardWrite(_)
            | WarnOnMultilinePaste(_) => SettingsTab::Mouse,
            NotifyBlocked(_)
            | NotifyDone(_)
            | NotificationStyle(_)
            | NotifyDelayMs(_)
            | SoundEnabled(_)
            | SoundMutedAgent { .. } => SettingsTab::Notifications,
            LaunchOverride { .. } => SettingsTab::Agents,
            _ => SettingsTab::General,
        }
    }

    /// Font changes rebuild DirectWrite cell metrics on every open pane.
    pub fn rebuilds_font_metrics(&self) -> bool {
        matches!(self, Self::FontFamily(_) | Self::FontSize(_))
    }

    /// Writes the change into `cfg` (clamped/snapped), as `ConfigStore::update` would.
    pub fn apply_to(&self, cfg: &mut AppConfig) {
        use SettingChange::*;
        match self {
            GroupSessionsByFolder(v) => cfg.group_sessions_by_folder = *v,
            NameNewSessions(v) => cfg.name_new_sessions = *v,
            KeepRunningInTray(v) => cfg.keep_running_in_tray = *v,
            DefaultFolder(v) => {
                cfg.default_folder = v
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            }
            DefaultShellId(v) => {
                cfg.default_shell_id = v
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            }
            Appearance(v) => cfg.appearance = *v,
            TerminalTheme(v) => cfg.terminal_theme = v.clone(),
            FontFamily(v) => cfg.font_family = v.clone(),
            FontSize(v) => cfg.font_size = clamp_font_size(i64::from(*v)),
            ShellIntegration(v) => cfg.shell_integration = *v,
            LogCommandOutput(v) => cfg.log_command_output = *v,
            CommandOutputLimitKb(v) => cfg.command_output_limit_kb = *v,
            SessionHistoryDays(v) => cfg.session_history_days = *v,
            UpdateAutomaticallyCheck(v) => cfg.update_automatically_check = *v,
            ReportMouseToApps(v) => cfg.mouse.report_mouse_to_apps = *v,
            CopyOnSelect(v) => cfg.mouse.copy_on_select = *v,
            MiddleClickPaste(v) => cfg.mouse.middle_click_paste = *v,
            RightClick(v) => cfg.mouse.right_click = *v,
            AllowAppClipboardWrite(v) => cfg.mouse.allow_app_clipboard_write = *v,
            WarnOnMultilinePaste(v) => cfg.mouse.warn_on_multiline_paste = *v,
            NotifyBlocked(v) => cfg.notify_blocked = *v,
            NotifyDone(v) => cfg.notify_done = *v,
            NotificationStyle(v) => cfg.notification_style = *v,
            NotifyDelayMs(v) => cfg.notify_delay_ms = (*v).min(MAX_DELAY_MS),
            SoundEnabled(v) => cfg.sound_enabled = *v,
            SoundMutedAgent { kind, muted } => {
                cfg.sound_muted_agents
                    .retain(|e| !e.eq_ignore_ascii_case(kind));
                if *muted {
                    cfg.sound_muted_agents.push(kind.clone());
                }
            }
            LaunchOverride { kind, argv } => {
                if argv.is_empty() {
                    cfg.agent_launch_overrides.remove(kind);
                } else {
                    cfg.agent_launch_overrides
                        .insert(kind.clone(), argv.clone());
                }
            }
        }
        // Snap out-of-range values (output limit, retention, empty theme/font) like a reload.
        *cfg = std::mem::take(cfg).normalized();
    }
}

/// Applies one control change to `cfg`; run inside `ConfigStore::update`.
pub fn apply(cfg: &mut AppConfig, change: SettingChange) {
    change.apply_to(cfg);
}

// ------------------------------------------------------------------ actions

/// Buttons that need the OS or a service; the shell runs them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsAction {
    /// Default folder `Choose…` (`shell_ui::pick_folder`); answer with `FolderPicked`.
    ChooseDefaultFolder,
    OpenThemesFolder,
    ShowSnippet(IntegrationShellKind),
    /// Confirmed *Clear ended history…*.
    ClearEndedHistory,
    CheckForUpdates,
    ShowAbout,
    SendTestNotification,
    /// `Install / Reinstall atlas command` (`HKCU\Environment` `PATH`).
    InstallCliPath,
    InstallIntegration(String),
    UninstallIntegration(String),
    RefreshIntegrations,
    ReloadManifests,
    OpenUserManifestsFolder,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingsIntent {
    SelectTab(SettingsTab),
    Change(SettingChange),
    FontSizeDecrease,
    FontSizeIncrease,
    /// Result of `ChooseDefaultFolder` (`None` when the picker was cancelled).
    FolderPicked(Option<String>),
    Action(SettingsAction),
    /// *Clear ended history…* button: asks for confirmation first.
    RequestClearHistory,
    ConfirmClearHistory,
    CancelConfirm,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingsOutcome {
    None,
    /// Write through `ConfigStore` now, then wake the main window to apply it live.
    Patch(SettingChange),
    Action(SettingsAction),
    /// Show a confirmation prompt.
    Confirm {
        prompt: String,
    },
}

/// Hook Integrations table row (Settings ▸ Agents).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookRow {
    pub kind: String,
    pub mechanism: String,
    pub status: String,
    pub cli: String,
    pub config_file: String,
    /// `Install` or `Uninstall`; `None` when the agent has no hook mechanism.
    pub action: Option<SettingsAction>,
}

pub const HOOK_COLUMNS: [&str; 6] = ["Kind", "Mechanism", "Status", "CLI", "Config file", ""];

pub fn hook_rows(statuses: &[IntegrationStatus]) -> Vec<HookRow> {
    statuses
        .iter()
        .map(|s| HookRow {
            kind: s.kind.clone(),
            mechanism: s.mechanism.as_str().to_string(),
            status: s.state_text(),
            cli: if s.cli_path.is_some() {
                "found"
            } else {
                "not found"
            }
            .to_string(),
            config_file: s.config_path.clone().unwrap_or_default(),
            action: match s.mechanism {
                IntegrationMechanism::Hook if s.installed => {
                    Some(SettingsAction::UninstallIntegration(s.kind.clone()))
                }
                IntegrationMechanism::Hook => {
                    Some(SettingsAction::InstallIntegration(s.kind.clone()))
                }
                IntegrationMechanism::None => None,
            },
        })
        .collect()
}

/// `atlas.exe` PATH button label.
pub fn cli_path_button_label(on_path: bool) -> &'static str {
    if on_path {
        "Reinstall atlas command"
    } else {
        "Install atlas command"
    }
}

pub fn cli_path_status_text(on_path: bool) -> &'static str {
    if on_path {
        "atlas is on PATH"
    } else {
        "atlas is not on PATH"
    }
}

/// Launch override as the text shown in its editor. Arguments containing
/// whitespace or quotes are quoted so `parse_override_text` round-trips them.
pub fn override_text(argv: Option<&Vec<String>>) -> String {
    argv.map(|a| {
        a.iter()
            .map(|arg| quote_override_arg(arg))
            .collect::<Vec<_>>()
            .join(" ")
    })
    .unwrap_or_default()
}

fn quote_override_arg(arg: &str) -> String {
    let needs_quotes = arg
        .chars()
        .any(|c| c.is_whitespace() || c == '"' || c == '\'');
    if !needs_quotes {
        arg.to_string()
    } else if arg.contains('"') && !arg.contains('\'') {
        format!("'{arg}'")
    } else {
        format!("\"{arg}\"")
    }
}

/// Parses the override editor text into argv with the same tokenizer
/// `ConfigStore::set_launch_override` uses.
pub fn parse_override_text(text: &str) -> Vec<String> {
    crate::agents::split_command_tokens(text)
}

// ------------------------------------------------------------------ view model

/// The Settings window state: the selected tab and the config it edits.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsViewModel {
    tab: SettingsTab,
    config: AppConfig,
    confirming_clear: bool,
}

impl SettingsViewModel {
    pub fn new(config: AppConfig) -> Self {
        Self {
            tab: SettingsTab::General,
            config,
            confirming_clear: false,
        }
    }

    pub fn with_tab(mut self, tab: SettingsTab) -> Self {
        self.tab = tab;
        self
    }

    pub fn tab(&self) -> SettingsTab {
        self.tab
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    /// Replace the config after an external write (`config.json` changed elsewhere).
    pub fn set_config(&mut self, config: AppConfig) {
        self.config = config;
    }

    pub fn is_confirming_clear(&self) -> bool {
        self.confirming_clear
    }

    pub fn window_title(&self) -> &'static str {
        WINDOW_TITLE
    }

    /// Shortcuts tab rows (from the keymap-checked table).
    pub fn shortcut_rows(&self) -> Vec<ShortcutRow> {
        shortcut_rows()
    }

    fn patch(&mut self, change: SettingChange) -> SettingsOutcome {
        change.apply_to(&mut self.config);
        SettingsOutcome::Patch(change)
    }

    pub fn handle(&mut self, intent: SettingsIntent) -> SettingsOutcome {
        match intent {
            SettingsIntent::SelectTab(tab) => {
                self.tab = tab;
                SettingsOutcome::None
            }
            SettingsIntent::Change(change) => self.patch(change),
            SettingsIntent::FontSizeDecrease | SettingsIntent::FontSizeIncrease => {
                let delta = if intent == SettingsIntent::FontSizeIncrease {
                    1
                } else {
                    -1
                };
                let next = font_size_step(self.config.font_size, delta);
                if next == self.config.font_size {
                    return SettingsOutcome::None;
                }
                self.patch(SettingChange::FontSize(next))
            }
            SettingsIntent::FolderPicked(Some(folder)) => {
                self.patch(SettingChange::DefaultFolder(Some(folder)))
            }
            SettingsIntent::FolderPicked(None) => SettingsOutcome::None,
            SettingsIntent::Action(SettingsAction::ClearEndedHistory)
            | SettingsIntent::RequestClearHistory => {
                self.confirming_clear = true;
                SettingsOutcome::Confirm {
                    prompt: CLEAR_HISTORY_CONFIRM_TEXT.to_string(),
                }
            }
            SettingsIntent::ConfirmClearHistory => {
                if !std::mem::take(&mut self.confirming_clear) {
                    return SettingsOutcome::None;
                }
                SettingsOutcome::Action(SettingsAction::ClearEndedHistory)
            }
            SettingsIntent::CancelConfirm => {
                self.confirming_clear = false;
                SettingsOutcome::None
            }
            SettingsIntent::Action(action) => SettingsOutcome::Action(action),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_stepper_clamps_and_changes_patch_config() {
        let mut vm = SettingsViewModel::new(AppConfig {
            font_size: MAX_FONT_SIZE,
            ..AppConfig::default()
        });
        assert_eq!(
            vm.handle(SettingsIntent::FontSizeIncrease),
            SettingsOutcome::None
        );
        let out = vm.handle(SettingsIntent::FontSizeDecrease);
        assert_eq!(
            out,
            SettingsOutcome::Patch(SettingChange::FontSize(MAX_FONT_SIZE - 1))
        );
        vm.handle(SettingsIntent::Change(SettingChange::FontSize(2)));
        assert_eq!(vm.config().font_size, MIN_FONT_SIZE);
        vm.handle(SettingsIntent::Change(SettingChange::CopyOnSelect(
            ClipboardTarget::Clipboard,
        )));
        assert_eq!(vm.config().mouse.copy_on_select, ClipboardTarget::Clipboard);
        assert_eq!(
            history_choices().iter().map(|o| o.0).collect::<Vec<_>>(),
            [30, 90, 365, 0]
        );
    }

    #[test]
    fn override_text_round_trips() {
        assert_eq!(
            parse_override_text(r#"claude --model "big one""#),
            ["claude", "--model", "big one"]
        );
        let argv: Vec<String> = [
            r"C:\Program Files\nodejs\node.exe",
            "--model",
            "big one",
            r#"say "hi""#,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let text = override_text(Some(&argv));
        assert_eq!(
            text,
            r#""C:\Program Files\nodejs\node.exe" --model "big one" 'say "hi"'"#
        );
        assert_eq!(parse_override_text(&text), argv);
    }
}
