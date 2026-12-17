//! Tauri commands for the first-run launch gate (EULA, Default Folder), durable `config.json`
//! preferences, custom themes, user agent manifests and the Settings window.

use atlasterm_core::command_log::{BASH_SNIPPET, FISH_SNIPPET, POWERSHELL_SNIPPET, ZSH_SNIPPET};
use atlasterm_core::config::{needs_first_launch_prompt, resolve_default_folder, AppConfig};
use atlasterm_core::eula::{
    launch_phase, Acknowledgement, ACKNOWLEDGEMENTS, EULA_TEXT, EULA_VERSION,
};
use atlasterm_core::registry::unix_now_secs;
use atlasterm_core::theme::{load_custom_themes, AppearanceMode, CustomTheme};
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::Path;
use tauri::{
    AppHandle, Emitter, Manager, State, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

use crate::agent_monitor::ManifestReloadResult;
use crate::{apply_window_theme, prune_session_history, AppState};

/// Which first-run screen the main window shows, plus the resolved default folder.
#[derive(Debug, Clone, Serialize)]
pub struct LaunchState {
    pub eula_accepted: bool,
    pub eula_version: u32,
    /// `"eula"`, `"defaultFolder"` or `"ready"`.
    pub phase: &'static str,
    pub default_folder: String,
    pub default_folder_missing: bool,
    pub home: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EulaInfo {
    pub version: u32,
    pub text: &'static str,
    pub acknowledgements: &'static [Acknowledgement],
    pub app_version: &'static str,
}

fn home_dir() -> String {
    atlasterm_win::default_cwd().display().to_string()
}

pub(crate) fn launch_state(state: &AppState) -> LaunchState {
    let cfg = state.config.load();
    let eula_ok = state.eula_ok_for(&cfg);
    let home = atlasterm_win::default_cwd();
    let res = resolve_default_folder(&cfg, &home, &|p: &Path| p.is_dir());
    let flags = *state.launch.lock().unwrap_or_else(|e| e.into_inner());
    let needs_prompt =
        !flags.folder_prompt_answered && needs_first_launch_prompt(flags.started_fresh, &res);
    LaunchState {
        eula_accepted: eula_ok,
        eula_version: EULA_VERSION,
        phase: launch_phase(eula_ok, needs_prompt).as_str(),
        default_folder: res.path,
        default_folder_missing: res.is_missing,
        home: home.display().to_string(),
    }
}

fn emit_config(app: &AppHandle, cfg: &AppConfig) {
    let _ = app.emit("config-changed", cfg);
}

// -----------------------------------------------------------------------------
// Launch gate
// -----------------------------------------------------------------------------

#[tauri::command]
pub fn app_launch_state(state: State<'_, AppState>) -> LaunchState {
    launch_state(&state)
}

#[tauri::command]
pub fn eula_accept(app: AppHandle, state: State<'_, AppState>) -> Result<LaunchState, String> {
    let cfg = state
        .config
        .update(|cfg| cfg.eula_accepted_version = EULA_VERSION)
        .map_err(|err| err.to_string())?;
    emit_config(&app, &cfg);
    Ok(launch_state(&state))
}

#[tauri::command]
pub fn app_quit(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
pub fn eula_info() -> EulaInfo {
    EulaInfo {
        version: EULA_VERSION,
        text: EULA_TEXT,
        acknowledgements: ACKNOWLEDGEMENTS,
        app_version: atlasterm_core::VERSION,
    }
}

// -----------------------------------------------------------------------------
// Default folder
// -----------------------------------------------------------------------------

#[tauri::command]
pub async fn default_folder_pick(
    window: WebviewWindow,
    start: Option<String>,
) -> Result<Option<String>, String> {
    let owner = window_hwnd(&window);
    tokio::task::spawn_blocking(move || {
        let start = start.filter(|s| !s.trim().is_empty());
        atlasterm_win::shell_ui::pick_folder(owner, start.as_deref().map(Path::new))
            .map(|picked| picked.map(|p| p.display().to_string()))
    })
    .await
    .map_err(|err| err.to_string())?
}

#[cfg(windows)]
fn window_hwnd(window: &WebviewWindow) -> Option<isize> {
    window.hwnd().ok().map(|h| h.0 as isize)
}

#[cfg(not(windows))]
fn window_hwnd(_window: &WebviewWindow) -> Option<isize> {
    None
}

/// Saves the default folder (`None` = `%USERPROFILE%`) and applies it to the session. On the
/// first-launch prompt it also points the starter section and pane at it.
#[tauri::command]
pub fn default_folder_set(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<LaunchState, String> {
    let folder = match path.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => {
            if !Path::new(p).is_dir() {
                return Err(format!("not a folder: {p}"));
            }
            p.to_string()
        }
        None => home_dir(),
    };
    let cfg = state
        .config
        .update(|cfg| cfg.default_folder = Some(folder.clone()))
        .map_err(|err| err.to_string())?;

    let mut payload = state.sessions.set_default_folder(folder.clone());
    let first_launch = {
        let mut flags = state.launch.lock().unwrap_or_else(|e| e.into_inner());
        let first = flags.started_fresh && !flags.folder_prompt_answered;
        flags.folder_prompt_answered = true;
        first
    };
    if first_launch {
        payload = state.sessions.apply_first_launch_folder(folder);
    }
    let _ = app.emit("session-updated", payload);
    emit_config(&app, &cfg);
    Ok(launch_state(&state))
}

// -----------------------------------------------------------------------------
// Config
// -----------------------------------------------------------------------------

#[tauri::command]
pub fn config_get(state: State<'_, AppState>) -> AppConfig {
    state.config.load()
}

#[tauri::command]
pub fn config_update(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: Map<String, Value>,
) -> Result<AppConfig, String> {
    let before = state.config.load();
    let cfg = state
        .config
        .apply_patch(&patch)
        .map_err(|err| err.to_string())?;

    if cfg.default_shell_id != before.default_shell_id {
        let _ = state
            .sessions
            .set_default_shell_id(cfg.default_shell_id.clone());
    }
    if cfg.session_history_days != before.session_history_days {
        let registry = std::sync::Arc::clone(&state.registry);
        let days = cfg.session_history_days;
        let app_for_prune = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if prune_session_history(&registry, days) > 0 {
                let _ = app_for_prune.emit("registry-changed", ());
            }
        });
    }
    if cfg.appearance != before.appearance {
        apply_window_theme(&app, appearance_name(cfg.appearance));
    }
    emit_config(&app, &cfg);
    Ok(cfg)
}

fn appearance_name(mode: AppearanceMode) -> &'static str {
    match mode {
        AppearanceMode::System => "system",
        AppearanceMode::Light => "light",
        AppearanceMode::Dark => "dark",
    }
}

// -----------------------------------------------------------------------------
// Themes, data folders and agents
// -----------------------------------------------------------------------------

#[tauri::command]
pub async fn themes_list() -> Result<Vec<CustomTheme>, String> {
    tokio::task::spawn_blocking(|| load_custom_themes(&atlasterm_win::data_dir().join("themes")))
        .await
        .map_err(|err| err.to_string())
}

/// Opens `%LOCALAPPDATA%\AtlasTerm\<kind>` in Explorer. Only `themes` and `agents` are allowed.
#[tauri::command]
pub fn open_data_folder(kind: String) -> Result<(), String> {
    let sub = match kind.as_str() {
        "themes" => "themes",
        "agents" => "agents",
        other => return Err(format!("unknown data folder: {other}")),
    };
    atlasterm_win::shell_ui::open_folder(&atlasterm_win::data_dir().join(sub))
}

#[tauri::command]
pub async fn agents_reload_manifests(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ManifestReloadResult, String> {
    let monitor = std::sync::Arc::clone(&state.monitor);
    let result = tokio::task::spawn_blocking(move || {
        monitor.reload_manifests(&atlasterm_win::data_dir().join("agents"))
    })
    .await
    .map_err(|err| err.to_string())?;
    let _ = app.emit("manifests-changed", &result);
    Ok(result)
}

#[tauri::command]
pub fn agent_launch_override_set(
    app: AppHandle,
    state: State<'_, AppState>,
    manifest_id: String,
    command_line: Option<String>,
) -> Result<AppConfig, String> {
    let cfg = state
        .config
        .set_launch_override(&manifest_id, command_line.as_deref())
        .map_err(|err| err.to_string())?;
    emit_config(&app, &cfg);
    Ok(cfg)
}

// -----------------------------------------------------------------------------
// Snippets and history
// -----------------------------------------------------------------------------

#[tauri::command]
pub fn shell_integration_snippet(kind: String) -> Result<String, String> {
    match kind.as_str() {
        "powershell" => Ok(POWERSHELL_SNIPPET.to_string()),
        "bash" => Ok(BASH_SNIPPET.to_string()),
        "zsh" => Ok(ZSH_SNIPPET.to_string()),
        "fish" => Ok(FISH_SNIPPET.to_string()),
        other => Err(format!("unknown shell kind: {other}")),
    }
}

#[tauri::command]
pub async fn registry_clear_ended_history(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    let registry = std::sync::Arc::clone(&state.registry);
    let removed = tokio::task::spawn_blocking(move || {
        registry.prune_sessions_older_than(unix_now_secs() + 1.0)
    })
    .await
    .map_err(|err| err.to_string())?;
    let _ = app.emit("registry-changed", ());
    Ok(removed)
}

// -----------------------------------------------------------------------------
// Settings window
// -----------------------------------------------------------------------------

const SETTINGS_TABS: [&str; 5] = ["general", "mouse", "agents", "notifications", "shortcuts"];

fn settings_tab(tab: Option<&str>) -> &'static str {
    tab.and_then(|t| {
        SETTINGS_TABS
            .iter()
            .copied()
            .find(|k| k.eq_ignore_ascii_case(t))
    })
    .unwrap_or("general")
}

#[tauri::command]
pub fn open_settings_window(
    app: AppHandle,
    tab: Option<String>,
    theme: Option<String>,
) -> Result<(), String> {
    let tab = settings_tab(tab.as_deref());
    if let Some(existing) = app.get_webview_window("settings") {
        let _ = existing.emit("settings-window-tab", tab);
        let _ = existing.unminimize();
        let _ = existing.set_focus();
        return Ok(());
    }

    let url = format!("index.html?window=settings&tab={tab}");
    let win_theme = match theme.as_deref() {
        Some("light") => Theme::Light,
        _ => Theme::Dark,
    };
    WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App(url.into()))
        .title("AtlasTerm — Settings")
        .inner_size(760.0, 600.0)
        .min_inner_size(640.0, 480.0)
        .theme(Some(win_theme))
        .build()
        .map_err(|err| err.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_tab_defaults_to_general_and_rejects_unknown() {
        assert_eq!(settings_tab(None), "general");
        assert_eq!(settings_tab(Some("Mouse")), "mouse");
        assert_eq!(settings_tab(Some("agents")), "agents");
        assert_eq!(settings_tab(Some("shortcuts")), "shortcuts");
        assert_eq!(settings_tab(Some("../evil")), "general");
    }

    #[test]
    fn snippets_cover_four_shells_and_reject_others() {
        for kind in ["powershell", "bash", "zsh", "fish"] {
            assert!(!shell_integration_snippet(kind.into()).unwrap().is_empty());
        }
        assert!(shell_integration_snippet("cmd".into()).is_err());
    }

    #[test]
    fn open_data_folder_rejects_other_kinds() {
        assert!(open_data_folder("C:\\Windows".into()).is_err());
        assert!(open_data_folder("logs".into()).is_err());
    }

    #[test]
    fn eula_info_lists_acknowledgements() {
        let info = eula_info();
        assert_eq!(info.version, EULA_VERSION);
        assert_eq!(info.acknowledgements.len(), 4);
        assert!(!info.text.is_empty());
    }
}
