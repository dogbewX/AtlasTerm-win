//! Native Win32 + Direct2D Settings window (`Ctrl+,`, spec 10 §3).
//!
//! One instance, 760x520 DIPs, titled `AtlasTerm — Settings`, raised if already open, on its
//! own window class on `atlasterm-win`'s `d2d_window` host (Per-Monitor DPI, 0% idle CPU,
//! cleanup on `WM_DESTROY`).
//!
//! The tab state and every control → `config.json` mapping live in
//! `atlasterm_core::settings_view`. [`rows`] turns that model into the rows each tab shows (pure
//! Rust, tested below); the window paints them and forwards clicks as `SettingsIntent`s. Every
//! `SettingsOutcome::Patch` is written through `ConfigStore` immediately and broadcast as
//! `config-changed` through the `NativeUiSink` / `WindowWaker`, so the main window applies it
//! live (font size changes rebuild the DirectWrite cell metrics on its next frame).

use atlasterm_core::config::AppConfig;
use atlasterm_core::settings_view::{
    app_clipboard_write_choices, appearance_choices, clipboard_target_choices,
    cli_path_button_label, cli_path_status_text, history_choices, is_agent_muted,
    notification_style_choices, output_limit_choices, override_text, right_click_choices,
    snippet_choices, HookRow, SettingChange, SettingsAction, SettingsIntent,
    SettingsTab, ThemeChoice, HOOK_COLUMNS, SHORTCUTS,
};

/// Window class registered for the Settings window.
pub const CLASS_NAME: &str = "AtlasTermSettingsWindow";

// Spec 10 §3: the Settings window opens at 760x520 DIPs (size owned by `settings_view`).
const _: () = assert!(
    atlasterm_core::settings_view::WINDOW_WIDTH == 760
        && atlasterm_core::settings_view::WINDOW_HEIGHT == 520
);

/// Terminal font families offered by the picker (the current value is always listed too).
pub const FONT_FAMILIES: [&str; 3] = ["Cascadia Mono", "Consolas", "Courier New"];

/// Flip-back delay choices (ms).
pub const DELAY_CHOICES: [u64; 5] = [0, 1_000, 1_500, 3_000, 10_000];

/// Data the rows need that does not live in `config.json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SettingsContext {
    /// `(shell id, display name)` of discovered shells.
    pub shells: Vec<(String, String)>,
    pub themes: Vec<ThemeChoice>,
    /// `(manifest id, display name)` of the bundled + user agent manifests.
    pub agents: Vec<(String, String)>,
    /// `None` while the PATH status is loading.
    pub cli_on_path: Option<bool>,
    pub hooks: Vec<HookRow>,
}

/// The control on the right of a settings row.
#[derive(Debug, Clone, PartialEq)]
pub enum RowControl {
    /// Section heading (no control).
    Heading,
    /// Read-only value.
    Info(String),
    Toggle { on: bool, intent: SettingsIntent },
    /// Picker: shows `value`; clicking opens a popup of `options`.
    Choice {
        value: String,
        options: Vec<(String, SettingsIntent)>,
    },
    Stepper {
        value: String,
        dec: SettingsIntent,
        inc: SettingsIntent,
    },
    /// Optional value text plus buttons.
    Buttons {
        value: Option<String>,
        buttons: Vec<(String, SettingsIntent)>,
    },
    /// Table row (hook integrations): cells plus an optional action button.
    Cells {
        cells: Vec<String>,
        action: Option<(String, SettingsIntent)>,
    },
    /// Editable launch override for one agent kind.
    Override { kind: String, value: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsRow {
    pub label: String,
    pub control: RowControl,
}

fn row(label: &str, control: RowControl) -> SettingsRow {
    SettingsRow {
        label: label.to_string(),
        control,
    }
}

fn toggle(label: &str, on: bool, change: fn(bool) -> SettingChange) -> SettingsRow {
    row(
        label,
        RowControl::Toggle {
            on,
            intent: SettingsIntent::Change(change(!on)),
        },
    )
}

fn choice<T: PartialEq + Clone>(
    label: &str,
    current: &T,
    options: Vec<(T, String)>,
    change: impl Fn(T) -> SettingChange,
) -> SettingsRow {
    let value = options
        .iter()
        .find(|(v, _)| v == current)
        .map(|(_, l)| l.clone())
        .unwrap_or_default();
    let options = options
        .into_iter()
        .map(|(v, l)| (l, SettingsIntent::Change(change(v))))
        .collect();
    row(label, RowControl::Choice { value, options })
}

fn action(label: &str, a: SettingsAction) -> (String, SettingsIntent) {
    (label.to_string(), SettingsIntent::Action(a))
}

fn delay_label(ms: u64) -> String {
    if ms == 0 {
        "Immediately".to_string()
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

/// The rows shown for `tab`.
pub fn rows(tab: SettingsTab, cfg: &AppConfig, ctx: &SettingsContext) -> Vec<SettingsRow> {
    use SettingChange as C;
    let mut out = Vec::new();
    match tab {
        SettingsTab::General => {
            out.push(row("Sessions", RowControl::Heading));
            out.push(toggle("Group sessions by folder", cfg.group_sessions_by_folder, C::GroupSessionsByFolder));
            out.push(toggle("Name new sessions", cfg.name_new_sessions, C::NameNewSessions));
            out.push(toggle("Keep running in tray", cfg.keep_running_in_tray, C::KeepRunningInTray));
            out.push(row(
                "Default folder",
                RowControl::Buttons {
                    value: Some(cfg.default_folder.clone().unwrap_or_else(|| "Home".into())),
                    buttons: vec![
                        action("Choose\u{2026}", SettingsAction::ChooseDefaultFolder),
                        ("Reset to Home".into(), SettingsIntent::Change(C::DefaultFolder(None))),
                    ],
                },
            ));
            let mut shells = vec![(None, "System default".to_string())];
            shells.extend(ctx.shells.iter().map(|(id, name)| (Some(id.clone()), name.clone())));
            out.push(choice("Default shell", &cfg.default_shell_id, shells, C::DefaultShellId));
            out.push(row("Appearance", RowControl::Heading));
            out.push(choice("Appearance", &cfg.appearance, appearance_choices(), C::Appearance));
            let themes: Vec<(String, String)> =
                ctx.themes.iter().map(|t| (t.id.clone(), t.label.clone())).collect();
            out.push(choice("Terminal theme", &cfg.terminal_theme, themes, C::TerminalTheme));
            out.push(row(
                "Themes folder",
                RowControl::Buttons {
                    value: None,
                    buttons: vec![action("Open themes folder", SettingsAction::OpenThemesFolder)],
                },
            ));
            let mut fonts: Vec<(String, String)> =
                FONT_FAMILIES.iter().map(|f| (f.to_string(), f.to_string())).collect();
            if !fonts.iter().any(|(f, _)| f == &cfg.font_family) {
                fonts.insert(0, (cfg.font_family.clone(), cfg.font_family.clone()));
            }
            out.push(choice("Font family", &cfg.font_family, fonts, C::FontFamily));
            out.push(row(
                "Font size",
                RowControl::Stepper {
                    value: format!("{} pt", cfg.font_size),
                    dec: SettingsIntent::FontSizeDecrease,
                    inc: SettingsIntent::FontSizeIncrease,
                },
            ));
            out.push(row("Shell integration", RowControl::Heading));
            out.push(toggle("Enable shell integration", cfg.shell_integration, C::ShellIntegration));
            out.push(toggle("Log command output", cfg.log_command_output, C::LogCommandOutput));
            out.push(choice(
                "Output limit",
                &cfg.command_output_limit_kb,
                output_limit_choices(),
                C::CommandOutputLimitKb,
            ));
            out.push(row(
                "Show snippet",
                RowControl::Buttons {
                    value: None,
                    buttons: snippet_choices()
                        .into_iter()
                        .map(|(k, l)| (l, SettingsIntent::Action(SettingsAction::ShowSnippet(k))))
                        .collect(),
                },
            ));
            out.push(row("History", RowControl::Heading));
            out.push(choice(
                "Keep history",
                &cfg.session_history_days,
                history_choices(),
                C::SessionHistoryDays,
            ));
            out.push(row(
                "Ended sessions",
                RowControl::Buttons {
                    value: None,
                    buttons: vec![("Clear ended history\u{2026}".into(), SettingsIntent::RequestClearHistory)],
                },
            ));
            out.push(row("Updates", RowControl::Heading));
            out.push(toggle(
                "Check for updates automatically",
                cfg.update_automatically_check,
                C::UpdateAutomaticallyCheck,
            ));
            out.push(row(
                "AtlasTerm",
                RowControl::Buttons {
                    value: Some(atlasterm_core::VERSION.to_string()),
                    buttons: vec![
                        action("Check for Updates\u{2026}", SettingsAction::CheckForUpdates),
                        action("About", SettingsAction::ShowAbout),
                    ],
                },
            ));
        }
        SettingsTab::Mouse => {
            let m = &cfg.mouse;
            out.push(toggle("Report mouse to apps", m.report_mouse_to_apps, C::ReportMouseToApps));
            out.push(choice("Copy on select", &m.copy_on_select, clipboard_target_choices(), C::CopyOnSelect));
            out.push(choice(
                "Middle-click pastes",
                &m.middle_click_paste,
                clipboard_target_choices(),
                C::MiddleClickPaste,
            ));
            out.push(choice("Right-click", &m.right_click, right_click_choices(), C::RightClick));
            out.push(choice(
                "Apps writing the clipboard (OSC 52)",
                &m.allow_app_clipboard_write,
                app_clipboard_write_choices(),
                C::AllowAppClipboardWrite,
            ));
            out.push(toggle("Warn on multiline paste", m.warn_on_multiline_paste, C::WarnOnMultilinePaste));
        }
        SettingsTab::Notifications => {
            out.push(toggle("Notify when an agent is blocked", cfg.notify_blocked, C::NotifyBlocked));
            out.push(toggle("Notify when an agent is done", cfg.notify_done, C::NotifyDone));
            out.push(choice("Style", &cfg.notification_style, notification_style_choices(), C::NotificationStyle));
            let mut delays: Vec<(u64, String)> =
                DELAY_CHOICES.iter().map(|d| (*d, delay_label(*d))).collect();
            if !DELAY_CHOICES.contains(&cfg.notify_delay_ms) {
                delays.push((cfg.notify_delay_ms, delay_label(cfg.notify_delay_ms)));
            }
            out.push(choice("Flip-back delay", &cfg.notify_delay_ms, delays, C::NotifyDelayMs));
            out.push(toggle("Play sounds", cfg.sound_enabled, C::SoundEnabled));
            if !ctx.agents.is_empty() {
                out.push(row("Mute sounds per agent", RowControl::Heading));
            }
            for (id, name) in &ctx.agents {
                let muted = is_agent_muted(&cfg.sound_muted_agents, id);
                out.push(row(
                    name,
                    RowControl::Toggle {
                        on: muted,
                        intent: SettingsIntent::Change(C::SoundMutedAgent {
                            kind: id.clone(),
                            muted: !muted,
                        }),
                    },
                ));
            }
            out.push(row(
                "Test",
                RowControl::Buttons {
                    value: None,
                    buttons: vec![action("Send test notification", SettingsAction::SendTestNotification)],
                },
            ));
        }
        SettingsTab::Agents => {
            let (status, label) = match ctx.cli_on_path {
                Some(on) => (cli_path_status_text(on).to_string(), cli_path_button_label(on)),
                None => ("Checking\u{2026}".to_string(), cli_path_button_label(false)),
            };
            out.push(row(
                "atlas command",
                RowControl::Buttons {
                    value: Some(status),
                    buttons: vec![action(label, SettingsAction::InstallCliPath)],
                },
            ));
            out.push(row("Hook integrations", RowControl::Heading));
            out.push(row(
                HOOK_COLUMNS[0],
                RowControl::Cells {
                    cells: HOOK_COLUMNS[1..5].iter().map(|s| s.to_string()).collect(),
                    action: None,
                },
            ));
            for hook in &ctx.hooks {
                let act = hook.action.clone().map(|a| {
                    let label = match a {
                        SettingsAction::UninstallIntegration(_) => "Uninstall",
                        _ => "Install",
                    };
                    (label.to_string(), SettingsIntent::Action(a))
                });
                out.push(row(
                    &hook.kind,
                    RowControl::Cells {
                        cells: vec![
                            hook.mechanism.clone(),
                            hook.status.clone(),
                            hook.cli.clone(),
                            hook.config_file.clone(),
                        ],
                        action: act,
                    },
                ));
            }
            out.push(row(
                "",
                RowControl::Buttons {
                    value: None,
                    buttons: vec![action("Refresh", SettingsAction::RefreshIntegrations)],
                },
            ));
            out.push(row("Launch overrides", RowControl::Heading));
            for (id, name) in &ctx.agents {
                out.push(row(
                    name,
                    RowControl::Override {
                        kind: id.clone(),
                        value: override_text(cfg.agent_launch_overrides.get(id)),
                    },
                ));
            }
            out.push(row(
                "Manifests",
                RowControl::Buttons {
                    value: None,
                    buttons: vec![
                        action("Reload manifests", SettingsAction::ReloadManifests),
                        action("Open user manifests folder", SettingsAction::OpenUserManifestsFolder),
                    ],
                },
            ));
        }
        SettingsTab::Shortcuts => {
            // One row per chord, straight from the keymap-checked table.
            for entry in SHORTCUTS {
                for chord in entry.chords {
                    out.push(row(entry.action, RowControl::Info(chord.label())));
                }
            }
        }
    }
    out
}

#[cfg(windows)]
pub use imp::SettingsWindowHost;

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex, OnceLock};

    use atlasterm_core::command_log::IntegrationShellKind;
    use atlasterm_core::registry::unix_now_secs;
    use atlasterm_core::settings_view::{
        hook_rows, parse_override_text, theme_choices, SettingChange, SettingsAction,
        SettingsIntent, SettingsOutcome, SettingsTab, SettingsViewModel, WINDOW_HEIGHT,
        WINDOW_TITLE, WINDOW_WIDTH,
    };
    use atlasterm_core::theme::{load_custom_themes, Rgb};
    use atlasterm_core::ui_kit::{
        Clipboard, KeyModifiers, Point, Rect, ScrollState, TextInputOutcome, TextInputState,
        TextKey, UiPalette,
    };
    use atlasterm_win::d2d_painter::{D2DPainter, TextAlign, UiFont, UiFontSize};
    use atlasterm_win::d2d_window::{
        system_prefers_dark, D2DWindow, Modifiers, WindowConfig, WindowContext, WindowEvent,
        WindowHandler, WindowWaker,
    };
    use atlasterm_win::menus::{track_raw_popup_id, RawMenuItem};
    use tracing::warn;

    use super::{rows, RowControl, SettingsContext, SettingsRow, CLASS_NAME};
    use crate::api_host::{emit_json, UiEventSink};
    use crate::sessions_window::ui_palette;
    use crate::{settings_commands, AppState};

    const SIDEBAR_W: f32 = 150.0;
    const ROW_H: f32 = 32.0;
    const LABEL_W: f32 = 230.0;

    enum Request {
        Tab(SettingsTab),
        Refresh,
    }

    /// Results posted by worker threads (installers, update checks) back to the window.
    enum Msg {
        Context(SettingsContext),
        Notice(String),
    }

    type Inbox = Rc<RefCell<Vec<Request>>>;
    type Results = Arc<Mutex<Vec<Msg>>>;

    /// Owner-side handle kept by the main window.
    #[derive(Default)]
    pub struct SettingsWindowHost {
        window: Option<D2DWindow>,
        waker: Arc<OnceLock<WindowWaker>>,
        inbox: Inbox,
    }

    impl SettingsWindowHost {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn is_open(&self) -> bool {
            self.window.as_ref().is_some_and(D2DWindow::is_open)
        }

        /// Opens the window on `tab` (or raises the open one and switches to `tab`).
        pub fn open(
            &mut self,
            state: &Arc<AppState>,
            ui: &Arc<dyn UiEventSink>,
            tab: Option<SettingsTab>,
        ) {
            if self.is_open() {
                if let Some(tab) = tab {
                    self.inbox.borrow_mut().push(Request::Tab(tab));
                    if let Some(w) = self.waker.get() {
                        w.wake();
                    }
                }
                if let Some(w) = &self.window {
                    w.raise();
                }
                return;
            }
            self.inbox.borrow_mut().clear();
            self.waker = Arc::new(OnceLock::new());
            let handler = SettingsWindow::new(
                Arc::clone(state),
                Arc::clone(ui),
                Rc::clone(&self.inbox),
                Arc::clone(&self.waker),
                tab.unwrap_or_default(),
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
                    let _ = self.waker.set(window.waker());
                    window.show();
                    window.raise();
                    self.window = Some(window);
                }
                Err(err) => warn!(error = %err, "failed to create the Settings window"),
            }
        }

        /// Re-reads `config.json` after a change made elsewhere.
        pub fn refresh(&self) {
            if self.is_open() {
                self.inbox.borrow_mut().push(Request::Refresh);
                if let Some(w) = self.waker.get() {
                    w.wake();
                }
            }
        }

        pub fn close(&mut self) {
            if let Some(window) = self.window.take() {
                window.destroy();
            }
            self.inbox.borrow_mut().clear();
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Hit {
        Tab(SettingsTab),
        Intent(SettingsIntent),
        Choice(usize),
        Override(String, String),
        OverlayCopy,
        OverlayClose,
        ConfirmYes,
        ConfirmNo,
    }

    enum Overlay {
        Snippet { title: String, text: String },
        Confirm(String),
    }

    struct SettingsWindow {
        state: Arc<AppState>,
        ui: Arc<dyn UiEventSink>,
        inbox: Inbox,
        waker: Arc<OnceLock<WindowWaker>>,
        results: Results,
        hwnd: isize,
        dpi: u32,
        width: f32,
        height: f32,
        palette: UiPalette,
        vm: SettingsViewModel,
        ctx: SettingsContext,
        rows: Vec<SettingsRow>,
        scroll: ScrollState,
        overlay: Option<Overlay>,
        editing: Option<(String, TextInputState)>,
        notice: Option<String>,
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

    fn snippet_name(kind: IntegrationShellKind) -> &'static str {
        match kind {
            IntegrationShellKind::PowerShell => "powershell",
            IntegrationShellKind::Bash => "bash",
            IntegrationShellKind::Zsh => "zsh",
            IntegrationShellKind::Fish => "fish",
            IntegrationShellKind::Unsupported => "",
        }
    }

    impl SettingsWindow {
        fn new(
            state: Arc<AppState>,
            ui: Arc<dyn UiEventSink>,
            inbox: Inbox,
            waker: Arc<OnceLock<WindowWaker>>,
            tab: SettingsTab,
        ) -> Self {
            let cfg = state.config.load();
            let ctx = SettingsContext {
                shells: state
                    .sessions
                    .available_shells()
                    .into_iter()
                    .map(|s| (s.id, s.name))
                    .collect(),
                themes: theme_choices(&load_custom_themes(&atlasterm_win::data_dir().join("themes"))),
                agents: state
                    .monitor
                    .bundled_manifests()
                    .into_iter()
                    .map(|m| (m.id, m.display_name))
                    .collect(),
                cli_on_path: None,
                hooks: Vec::new(),
            };
            let mut window = Self {
                palette: ui_palette(cfg.appearance, system_prefers_dark()),
                vm: SettingsViewModel::new(cfg).with_tab(tab),
                state,
                ui,
                inbox,
                waker,
                results: Arc::new(Mutex::new(Vec::new())),
                hwnd: 0,
                dpi: 96,
                width: WINDOW_WIDTH as f32,
                height: WINDOW_HEIGHT as f32,
                ctx,
                rows: Vec::new(),
                scroll: ScrollState::new(0.0, 0.0),
                overlay: None,
                editing: None,
                notice: None,
                hits: Vec::new(),
            };
            window.rebuild();
            window.refresh_agents_context();
            window
        }

        fn rebuild(&mut self) {
            self.rows = rows(self.vm.tab(), self.vm.config(), &self.ctx);
            self.scroll
                .set_extent(self.rows.len() as f32 * ROW_H + 16.0, self.height);
        }

        /// Loads PATH and hook status on a worker thread (file and registry reads).
        fn refresh_agents_context(&self) {
            let results = Arc::clone(&self.results);
            let waker = Arc::clone(&self.waker);
            let mut ctx = self.ctx.clone();
            std::thread::spawn(move || {
                ctx.cli_on_path = Some(crate::integration_commands::path_status_now().on_path);
                ctx.hooks = hook_rows(&crate::integration_commands::status_now());
                push(&results, &waker, Msg::Context(ctx));
            });
        }

        fn background(&self, work: impl FnOnce() -> Option<String> + Send + 'static, refresh: bool) {
            let results = Arc::clone(&self.results);
            let waker = Arc::clone(&self.waker);
            let mut ctx = self.ctx.clone();
            std::thread::spawn(move || {
                if let Some(notice) = work() {
                    push(&results, &waker, Msg::Notice(notice));
                }
                if refresh {
                    ctx.cli_on_path = Some(crate::integration_commands::path_status_now().on_path);
                    ctx.hooks = hook_rows(&crate::integration_commands::status_now());
                    push(&results, &waker, Msg::Context(ctx));
                }
            });
        }

        fn intent(&mut self, intent: SettingsIntent) {
            match self.vm.handle(intent) {
                SettingsOutcome::None => {}
                SettingsOutcome::Patch(change) => self.patch(change),
                SettingsOutcome::Action(action) => self.run(action),
                SettingsOutcome::Confirm { prompt } => self.overlay = Some(Overlay::Confirm(prompt)),
            }
            self.rebuild();
        }

        /// Writes one change through `ConfigStore` and wakes every window to apply it live.
        fn patch(&mut self, change: SettingChange) {
            let before = self.state.config.load();
            match self.state.config.update(|c| change.apply_to(c)) {
                Ok(cfg) => {
                    settings_commands::apply_config_effects(&self.ui, &self.state, &before, &cfg);
                    self.palette = ui_palette(cfg.appearance, system_prefers_dark());
                    self.vm.set_config(cfg);
                }
                Err(err) => self.notice = Some(format!("Could not save settings: {err}")),
            }
        }

        fn run(&mut self, action: SettingsAction) {
            let state = Arc::clone(&self.state);
            let ui = Arc::clone(&self.ui);
            match action {
                SettingsAction::ChooseDefaultFolder => {
                    let start = self.vm.config().default_folder.clone();
                    let picked = settings_commands::default_folder_pick(Some(self.hwnd), start);
                    if let Ok(folder) = picked {
                        let next = self.vm.handle(SettingsIntent::FolderPicked(folder));
                        if let SettingsOutcome::Patch(change) = next {
                            self.patch(change);
                        }
                    }
                }
                SettingsAction::OpenThemesFolder => {
                    let _ = settings_commands::open_data_folder("themes".into());
                }
                SettingsAction::OpenUserManifestsFolder => {
                    let _ = settings_commands::open_data_folder("agents".into());
                }
                SettingsAction::ShowSnippet(kind) => {
                    if let Ok(text) = settings_commands::shell_integration_snippet(snippet_name(kind).into()) {
                        let title = format!("{kind:?} shell integration");
                        self.overlay = Some(Overlay::Snippet { title, text });
                    }
                }
                SettingsAction::ClearEndedHistory => self.background(
                    move || {
                        let removed = state.registry.prune_sessions_older_than(unix_now_secs() + 1.0);
                        ui.emit_registry_changed();
                        Some(format!("Removed {removed} ended session(s)"))
                    },
                    false,
                ),
                SettingsAction::CheckForUpdates => {
                    self.notice = Some("Checking for updates\u{2026}".into());
                    self.background(
                        move || {
                            let result = crate::update_service::update_check_now(&state);
                            match result {
                                Ok(result) => {
                                    emit_json(ui.as_ref(), "update-check-result", &result);
                                    let value = serde_json::to_value(&result).unwrap_or_default();
                                    Some(match value["status"].as_str() {
                                        Some("available") => format!(
                                            "AtlasTerm {} is available",
                                            value["info"]["version"].as_str().unwrap_or("")
                                        ),
                                        Some("upToDate") => "AtlasTerm is up to date".into(),
                                        _ => "Update check failed".into(),
                                    })
                                }
                                Err(err) => Some(format!("Update check failed: {err}")),
                            }
                        },
                        false,
                    );
                }
                SettingsAction::ShowAbout => {
                    self.ui.emit_event("show-about", serde_json::Value::Null);
                    self.ui.emit_event("focus-main-window", serde_json::Value::Null);
                }
                SettingsAction::SendTestNotification => state.notifications.show_test(),
                SettingsAction::InstallCliPath => self.background(
                    || {
                        Some(match crate::integration_commands::path_install_now() {
                            Ok(_) => "atlas command installed".into(),
                            Err(err) => format!("Could not install atlas: {err}"),
                        })
                    },
                    true,
                ),
                SettingsAction::InstallIntegration(kind) => self.background(
                    move || {
                        let results = crate::integration_commands::install_now(&[kind]);
                        results.first().map(|r| r.message.clone())
                    },
                    true,
                ),
                SettingsAction::UninstallIntegration(kind) => self.background(
                    move || Some(crate::integration_commands::uninstall_now(&kind).message),
                    true,
                ),
                SettingsAction::RefreshIntegrations => self.refresh_agents_context(),
                SettingsAction::ReloadManifests => self.background(
                    move || {
                        let result = state
                            .monitor
                            .reload_manifests(&atlasterm_win::data_dir().join("agents"));
                        emit_json(ui.as_ref(), "manifests-changed", &result);
                        Some("Manifests reloaded".into())
                    },
                    false,
                ),
            }
        }

        fn drain(&mut self) {
            let requests: Vec<Request> = std::mem::take(&mut *self.inbox.borrow_mut());
            for request in requests {
                match request {
                    Request::Tab(tab) => {
                        self.vm.handle(SettingsIntent::SelectTab(tab));
                        self.scroll.scroll_to(0.0);
                    }
                    Request::Refresh => {}
                }
            }
            let msgs: Vec<Msg> =
                std::mem::take(&mut *self.results.lock().unwrap_or_else(|e| e.into_inner()));
            for msg in msgs {
                match msg {
                    Msg::Context(ctx) => self.ctx = ctx,
                    Msg::Notice(text) => self.notice = Some(text),
                }
            }
            let cfg = self.state.config.load();
            self.palette = ui_palette(cfg.appearance, system_prefers_dark());
            self.vm.set_config(cfg);
            self.rebuild();
        }

        fn screen_point(&self, p: Point) -> (i32, i32) {
            let scale = self.dpi as f32 / 96.0;
            atlasterm_win::shell_ui::client_to_screen(self.hwnd, (p.x * scale) as i32, (p.y * scale) as i32)
        }

        fn click(&mut self, p: Point) {
            let hit = self.hits.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, h)| h.clone());
            if self.overlay.is_some() {
                match hit {
                    Some(Hit::OverlayCopy) => {
                        if let Some(Overlay::Snippet { text, .. }) = &self.overlay {
                            let _ = atlasterm_win::clipboard::write_text(text);
                            self.notice = Some("Snippet copied".into());
                        }
                        self.overlay = None;
                    }
                    Some(Hit::OverlayClose) => self.overlay = None,
                    Some(Hit::ConfirmYes) => {
                        self.overlay = None;
                        self.intent(SettingsIntent::ConfirmClearHistory);
                    }
                    Some(Hit::ConfirmNo) => {
                        self.overlay = None;
                        self.intent(SettingsIntent::CancelConfirm);
                    }
                    _ => {}
                }
                return;
            }
            if !matches!(hit, Some(Hit::Override(..))) {
                self.commit_override(false);
            }
            match hit {
                Some(Hit::Tab(tab)) => {
                    self.intent(SettingsIntent::SelectTab(tab));
                    self.scroll.scroll_to(0.0);
                }
                Some(Hit::Intent(intent)) => self.intent(intent),
                Some(Hit::Choice(index)) => {
                    let Some(RowControl::Choice { options, .. }) =
                        self.rows.get(index).map(|r| r.control.clone())
                    else {
                        return;
                    };
                    let items: Vec<RawMenuItem> = options
                        .iter()
                        .enumerate()
                        .map(|(i, (label, _))| RawMenuItem::Item {
                            id: i as u32 + 1,
                            label: label.clone(),
                            enabled: true,
                        })
                        .collect();
                    let (x, y) = self.screen_point(p);
                    if let Ok(Some(id)) = track_raw_popup_id(self.hwnd, &items, x, y) {
                        if let Some((_, intent)) = options.get(id as usize - 1) {
                            self.intent(intent.clone());
                        }
                    }
                }
                Some(Hit::Override(kind, value))
                    if self.editing.as_ref().map(|(k, _)| k) != Some(&kind) =>
                {
                    let mut input = TextInputState::single_line(&value);
                    input.select_all();
                    self.editing = Some((kind, input));
                }
                _ => {}
            }
        }

        fn commit_override(&mut self, cancel: bool) {
            if let Some((kind, input)) = self.editing.take() {
                if !cancel {
                    let argv = parse_override_text(input.text());
                    self.intent(SettingsIntent::Change(SettingChange::LaunchOverride { kind, argv }));
                }
            }
        }

        fn key_down(&mut self, vk: u16, m: Modifiers) {
            if self.overlay.is_some() {
                if vk == 0x1B {
                    if matches!(self.overlay, Some(Overlay::Confirm(_))) {
                        self.intent(SettingsIntent::CancelConfirm);
                    }
                    self.overlay = None;
                }
                return;
            }
            if let Some((_, input)) = self.editing.as_mut() {
                let key = match vk {
                    0x25 => Some(TextKey::Left),
                    0x27 => Some(TextKey::Right),
                    0x24 => Some(TextKey::Home),
                    0x23 => Some(TextKey::End),
                    0x08 => Some(TextKey::Backspace),
                    0x2E => Some(TextKey::Delete),
                    0x0D => Some(TextKey::Enter),
                    0x1B => Some(TextKey::Escape),
                    0x41..=0x5A if m.ctrl => Some(TextKey::Char((vk as u8 as char).to_ascii_lowercase())),
                    _ => None,
                };
                if let Some(key) = key {
                    let mods = KeyModifiers { ctrl: m.ctrl, shift: m.shift, alt: m.alt };
                    match input.handle_key(key, mods, &mut SystemClipboard) {
                        TextInputOutcome::Commit(_) => self.commit_override(false),
                        TextInputOutcome::Cancel => self.commit_override(true),
                        _ => {}
                    }
                }
                return;
            }
            match vk {
                0x1B => atlasterm_win::shell_ui::post_close(self.hwnd),
                // Ctrl+Tab / Ctrl+Shift+Tab switch tabs.
                0x09 if m.ctrl => {
                    let all = SettingsTab::ALL;
                    let i = all.iter().position(|t| *t == self.vm.tab()).unwrap_or(0);
                    let n = all.len();
                    let next = if m.shift { (i + n - 1) % n } else { (i + 1) % n };
                    self.intent(SettingsIntent::SelectTab(all[next]));
                    self.scroll.scroll_to(0.0);
                }
                0x26 => {
                    self.scroll.scroll_by(-ROW_H);
                }
                0x28 => {
                    self.scroll.scroll_by(ROW_H);
                }
                _ => {}
            }
        }

        // -------------------------------------------------------------- painting

        fn text(&self, painter: &mut D2DPainter, text: &str, rect: Rect, color: Rgb, font: UiFont, align: TextAlign) {
            let r = Rect::new(rect.x, rect.y + (rect.height - 16.0) / 2.0, rect.width, 16.0);
            painter.draw_text_clipped(text, font, r, color, align);
        }

        fn button(&mut self, painter: &mut D2DPainter, rect: Rect, label: &str, primary: bool, hit: Hit) {
            let pal = self.palette;
            painter.fill_rounded_rect(rect, 4.0, if primary { pal.working } else { pal.elevated });
            let fg = if primary { pal.canvas } else { pal.text };
            self.text(painter, label, rect, fg, UiFont::Regular(UiFontSize::S12), TextAlign::Center);
            self.hits.push((rect, hit));
        }

        fn button_w(label: &str) -> f32 {
            (label.chars().count() as f32 * 6.8 + 22.0).max(64.0)
        }

        fn paint_sidebar(&mut self, painter: &mut D2DPainter) {
            let pal = self.palette;
            painter.fill_rect(Rect::new(0.0, 0.0, SIDEBAR_W, self.height), pal.panel);
            painter.draw_line(Point::new(SIDEBAR_W - 0.5, 0.0), Point::new(SIDEBAR_W - 0.5, self.height), pal.border, 1.0);
            for (i, tab) in SettingsTab::ALL.iter().enumerate() {
                let r = Rect::new(8.0, 12.0 + i as f32 * 30.0, SIDEBAR_W - 16.0, 26.0);
                if *tab == self.vm.tab() {
                    painter.fill_rounded_rect(r, 4.0, pal.elevated);
                }
                let font = if *tab == self.vm.tab() { UiFont::Semibold(UiFontSize::S12) } else { UiFont::Regular(UiFontSize::S12) };
                self.text(painter, tab.label(), r.inset(10.0, 0.0), pal.text, font, TextAlign::Leading);
                self.hits.push((r, Hit::Tab(*tab)));
            }
            if let Some(notice) = self.notice.clone() {
                let r = Rect::new(8.0, self.height - 48.0, SIDEBAR_W - 16.0, 40.0);
                self.text(painter, &notice, r, pal.muted, UiFont::Regular(UiFontSize::S11), TextAlign::Leading);
            }
        }

        fn paint_rows(&mut self, painter: &mut D2DPainter) {
            let pal = self.palette;
            let area = Rect::new(SIDEBAR_W, 0.0, self.width - SIDEBAR_W, self.height);
            self.scroll.set_extent(self.rows.len() as f32 * ROW_H + 16.0, area.height);
            let offset = self.scroll.offset();
            painter.push_clip(area);
            let rows = self.rows.clone();
            let regular = UiFont::Regular(UiFontSize::S12);
            for (i, row) in rows.iter().enumerate() {
                let y = 8.0 + i as f32 * ROW_H - offset;
                if y + ROW_H < 0.0 || y > self.height {
                    continue;
                }
                let x0 = SIDEBAR_W + 20.0;
                let label_rect = Rect::new(x0, y, LABEL_W - 10.0, ROW_H);
                let ctl = Rect::new(x0 + LABEL_W, y + 4.0, area.right() - x0 - LABEL_W - 20.0, ROW_H - 8.0);
                match &row.control {
                    RowControl::Heading => {
                        self.text(painter, &row.label, Rect::new(x0, y + 6.0, 400.0, ROW_H - 6.0), pal.muted, UiFont::Semibold(UiFontSize::S11), TextAlign::Leading);
                        continue;
                    }
                    RowControl::Cells { .. } => {}
                    _ => self.text(painter, &row.label, label_rect, pal.text, regular, TextAlign::Leading),
                }
                match &row.control {
                    RowControl::Heading => {}
                    RowControl::Info(value) => {
                        self.text(painter, value, ctl, pal.muted, UiFont::Mono(UiFontSize::S12), TextAlign::Leading)
                    }
                    RowControl::Toggle { on, intent } => {
                        let track = Rect::new(ctl.x, ctl.y + 2.0, 36.0, 20.0);
                        painter.fill_rounded_rect(track, 10.0, if *on { pal.working } else { pal.elevated });
                        let knob_x = if *on { track.right() - 18.0 } else { track.x + 2.0 };
                        painter.fill_rounded_rect(Rect::new(knob_x, track.y + 2.0, 16.0, 16.0), 8.0, pal.text);
                        self.hits.push((Rect::new(ctl.x, y, 60.0, ROW_H), Hit::Intent(intent.clone())));
                    }
                    RowControl::Choice { value, .. } => {
                        let r = Rect::new(ctl.x, ctl.y, ctl.width.min(240.0), ctl.height);
                        painter.fill_rounded_rect(r, 4.0, pal.elevated);
                        self.text(painter, value, r.inset(8.0, 0.0), pal.text, regular, TextAlign::Leading);
                        self.text(painter, "\u{25BE}", r.inset(8.0, 0.0), pal.muted, regular, TextAlign::Trailing);
                        self.hits.push((r, Hit::Choice(i)));
                    }
                    RowControl::Stepper { value, dec, inc } => {
                        self.button(painter, Rect::new(ctl.x, ctl.y, 28.0, ctl.height), "\u{2212}", false, Hit::Intent(dec.clone()));
                        self.text(painter, value, Rect::new(ctl.x + 32.0, ctl.y, 60.0, ctl.height), pal.text, regular, TextAlign::Center);
                        self.button(painter, Rect::new(ctl.x + 96.0, ctl.y, 28.0, ctl.height), "+", false, Hit::Intent(inc.clone()));
                    }
                    RowControl::Buttons { value, buttons } => {
                        let mut x = ctl.x;
                        if let Some(v) = value {
                            let w = (ctl.width - buttons.iter().map(|(l, _)| Self::button_w(l) + 6.0).sum::<f32>()).max(60.0);
                            self.text(painter, v, Rect::new(x, ctl.y, w - 8.0, ctl.height), pal.muted, regular, TextAlign::Leading);
                            x += w;
                        }
                        for (label, intent) in buttons {
                            let w = Self::button_w(label);
                            self.button(painter, Rect::new(x, ctl.y, w, ctl.height), label, false, Hit::Intent(intent.clone()));
                            x += w + 6.0;
                        }
                    }
                    RowControl::Cells { cells, action } => {
                        let full = Rect::new(x0, y, area.right() - x0 - 20.0, ROW_H);
                        let widths = [80.0, 70.0, 110.0, 70.0];
                        self.text(painter, &row.label, Rect::new(full.x, y, 84.0, ROW_H), pal.text, regular, TextAlign::Leading);
                        let mut x = full.x + 88.0;
                        for (n, cell) in cells.iter().enumerate() {
                            let w = widths.get(n).copied().unwrap_or((full.right() - x - 90.0).max(60.0));
                            self.text(painter, cell, Rect::new(x, y, w - 6.0, ROW_H), pal.muted, UiFont::Regular(UiFontSize::S11), TextAlign::Leading);
                            x += w;
                        }
                        if let Some((label, intent)) = action {
                            let r = Rect::new(full.right() - 84.0, y + 4.0, 84.0, ROW_H - 8.0);
                            self.button(painter, r, label, false, Hit::Intent(intent.clone()));
                        }
                    }
                    RowControl::Override { kind, value } => {
                        let r = Rect::new(ctl.x, ctl.y, ctl.width, ctl.height);
                        let editing = self.editing.as_ref().filter(|(k, _)| k == kind).map(|(_, input)| input.text().to_string());
                        painter.fill_rounded_rect(r, 4.0, pal.canvas);
                        painter.stroke_rect(r, if editing.is_some() { pal.working } else { pal.border });
                        let (shown, color) = match &editing {
                            Some(text) => (text.clone(), pal.text),
                            None if value.is_empty() => ("Default launch command".to_string(), pal.muted),
                            None => (value.clone(), pal.text),
                        };
                        self.text(painter, &shown, r.inset(6.0, 0.0), color, UiFont::Mono(UiFontSize::S12), TextAlign::Leading);
                        self.hits.push((r, Hit::Override(kind.clone(), value.clone())));
                    }
                }
            }
            painter.pop_clip();
        }

        fn paint_overlay(&mut self, painter: &mut D2DPainter) {
            let pal = self.palette;
            let (title, body, confirm) = match &self.overlay {
                None => return,
                Some(Overlay::Snippet { title, text }) => (title.clone(), text.clone(), false),
                Some(Overlay::Confirm(prompt)) => ("Clear ended history".to_string(), prompt.clone(), true),
            };
            painter.fill_rect_alpha(Rect::new(0.0, 0.0, self.width, self.height), Rgb::new(0, 0, 0), 0.45);
            let lines: Vec<&str> = body.lines().take(16).collect();
            let h = 110.0 + lines.len() as f32 * 15.0;
            let w = (self.width - 80.0).min(620.0);
            let card = Rect::new((self.width - w) / 2.0, ((self.height - h) / 2.0).max(8.0), w, h);
            painter.fill_rounded_rect(card, 8.0, pal.panel);
            painter.stroke_rect(card, pal.border);
            self.text(painter, &title, Rect::new(card.x + 20.0, card.y + 14.0, w - 40.0, 22.0), pal.text, UiFont::Semibold(UiFontSize::S15), TextAlign::Leading);
            let font = if confirm { UiFont::Regular(UiFontSize::S12) } else { UiFont::Mono(UiFontSize::S11) };
            for (n, line) in lines.iter().enumerate() {
                let r = Rect::new(card.x + 20.0, card.y + 46.0 + n as f32 * 15.0, w - 40.0, 15.0);
                painter.draw_text_clipped(line, font, r, pal.text, TextAlign::Leading);
            }
            let primary = Rect::new(card.right() - 104.0, card.bottom() - 44.0, 84.0, 28.0);
            let secondary = Rect::new(card.right() - 196.0, card.bottom() - 44.0, 84.0, 28.0);
            if confirm {
                self.button(painter, secondary, "Cancel", false, Hit::ConfirmNo);
                self.button(painter, primary, "Clear", true, Hit::ConfirmYes);
            } else {
                self.button(painter, secondary, "Close", false, Hit::OverlayClose);
                self.button(painter, primary, "Copy", true, Hit::OverlayCopy);
            }
        }
    }

    fn push(results: &Results, waker: &OnceLock<WindowWaker>, msg: Msg) {
        results.lock().unwrap_or_else(|e| e.into_inner()).push(msg);
        if let Some(w) = waker.get() {
            w.wake();
        }
    }

    impl WindowHandler for SettingsWindow {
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
                    self.drain();
                    true
                }
                WindowEvent::MouseDown {
                    button: atlasterm_core::ui_kit::MouseButton::Left,
                    point,
                    ..
                } => {
                    self.click(point);
                    true
                }
                WindowEvent::Wheel { delta, .. } => self.scroll.wheel((delta * 120.0) as i32, ROW_H * 2.0),
                WindowEvent::KeyDown { vk, modifiers, .. } => {
                    self.key_down(vk, modifiers);
                    true
                }
                WindowEvent::Char(ch) => {
                    if let Some((_, input)) = self.editing.as_mut() {
                        if !ch.is_control() {
                            input.insert_char(ch);
                        }
                    }
                    true
                }
                WindowEvent::ThemeChanged { dark } => {
                    self.palette = ui_palette(self.vm.config().appearance, dark);
                    true
                }
                _ => false,
            }
        }

        fn paint(&mut self, painter: &mut D2DPainter) {
            self.hits.clear();
            self.paint_rows(painter);
            self.paint_sidebar(painter);
            self.paint_overlay(painter);
        }

        fn clear_color(&self) -> Rgb {
            self.palette.canvas
        }

        fn on_destroy(&mut self) {
            self.inbox.borrow_mut().clear();
            self.results.lock().unwrap_or_else(|e| e.into_inner()).clear();
            self.editing = None;
            self.overlay = None;
            self.hits.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlasterm_core::settings_view::shortcut_rows;
    use atlasterm_core::config::{MAX_FONT_SIZE, MIN_FONT_SIZE};

    fn labels(tab: SettingsTab) -> Vec<String> {
        rows(tab, &AppConfig::default(), &SettingsContext::default())
            .into_iter()
            .map(|r| r.label)
            .collect()
    }

    #[test]
    fn general_tab_lists_the_spec_controls() {
        let l = labels(SettingsTab::General);
        for want in [
            "Group sessions by folder",
            "Name new sessions",
            "Keep running in tray",
            "Default folder",
            "Default shell",
            "Appearance",
            "Terminal theme",
            "Font family",
            "Font size",
            "Output limit",
            "Show snippet",
            "Keep history",
            "Ended sessions",
            "Check for updates automatically",
        ] {
            assert!(l.iter().any(|x| x == want), "missing {want}");
        }
    }

    #[test]
    fn toggles_patch_the_opposite_value() {
        let cfg = AppConfig {
            keep_running_in_tray: true,
            ..AppConfig::default()
        };
        let rows = rows(SettingsTab::General, &cfg, &SettingsContext::default());
        let tray = rows.iter().find(|r| r.label == "Keep running in tray").unwrap();
        assert_eq!(
            tray.control,
            RowControl::Toggle {
                on: true,
                intent: SettingsIntent::Change(SettingChange::KeepRunningInTray(false)),
            }
        );
    }

    #[test]
    fn font_stepper_stays_in_range() {
        const { assert!(MIN_FONT_SIZE < MAX_FONT_SIZE) };
        let rows = rows(SettingsTab::General, &AppConfig::default(), &SettingsContext::default());
        assert!(rows.iter().any(|r| matches!(
            r.control,
            RowControl::Stepper {
                dec: SettingsIntent::FontSizeDecrease,
                inc: SettingsIntent::FontSizeIncrease,
                ..
            }
        )));
    }

    #[test]
    fn shortcuts_tab_is_generated_from_the_keymap_table() {
        let rows = rows(SettingsTab::Shortcuts, &AppConfig::default(), &SettingsContext::default());
        assert_eq!(rows.len(), shortcut_rows().len());
        assert!(rows
            .iter()
            .any(|r| matches!(&r.control, RowControl::Info(c) if c == "Ctrl+,")));
    }
}
