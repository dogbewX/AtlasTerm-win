//! Windows System Tray icon and menu (spec 05). The menu/tooltip model comes from
//! `atlasterm_core::notify::tray_model`; `NotificationService` refreshes it on change.

use atlasterm_core::notify::{
    build_tray_menu, summarize, tooltip, tray_left_click, TrayClickAction, TrayCommand, TrayEntry,
};
use atlasterm_core::session::MutationOutcome;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::notifications::focus_pane_from_shell;
use crate::AppState;

pub const TRAY_ID: &str = "main";

/// Unminimizes, shows and focuses the main window.
pub fn show_main_window(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
    }
}

/// Payload of the `"tray-action"` Tauri event.
#[derive(Debug, Clone, Serialize)]
pub struct TrayActionEvent {
    pub action: &'static str,
}

/// Builds a native menu from the tray model.
pub fn build_menu(app: &AppHandle, entries: &[TrayEntry]) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    for (idx, entry) in entries.iter().enumerate() {
        match entry {
            TrayEntry::Info(text) => {
                let item =
                    MenuItem::with_id(app, format!("info:{idx}"), text, false, None::<&str>)?;
                menu.append(&item)?;
            }
            TrayEntry::Separator => menu.append(&PredefinedMenuItem::separator(app)?)?,
            TrayEntry::Agent { id, label } => {
                menu.append(&MenuItem::with_id(app, id, label, true, None::<&str>)?)?;
            }
            TrayEntry::Action { id, label, enabled } => {
                menu.append(&MenuItem::with_id(app, id, label, *enabled, None::<&str>)?)?;
            }
        }
    }
    Ok(menu)
}

/// Creates the tray icon with the initial menu and tooltip. Called once from `.setup`.
pub fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let session = app.state::<AppState>().sessions.snapshot().session;
    let menu = build_menu(app, &build_tray_menu(&session))?;
    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip(tooltip(&summarize(&session)))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| handle_menu_id(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                handle_left_click(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn handle_menu_id(app: &AppHandle, id: &str) {
    let Some(cmd) = TrayCommand::from_menu_id(id) else {
        return;
    };
    match cmd {
        TrayCommand::Agent(pane_id) => focus_pane_from_shell(app, &pane_id),
        TrayCommand::NextBlocked => jump_to_next_blocked(app),
        TrayCommand::NewAgent => {
            show_main_window(app);
            let _ = app.emit("tray-action", TrayActionEvent { action: "newAgent" });
        }
        TrayCommand::Open => show_main_window(app),
        TrayCommand::Settings => {
            show_main_window(app);
            let _ = app.emit(
                "tray-action",
                TrayActionEvent {
                    action: "openSettings",
                },
            );
        }
        TrayCommand::Quit => app.exit(0),
    }
}

fn handle_left_click(app: &AppHandle) {
    let shown = app
        .get_webview_window("main")
        .is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(true));
    let blocked = summarize(&app.state::<AppState>().sessions.snapshot().session).blocked;
    match tray_left_click(shown, blocked) {
        TrayClickAction::JumpToNextBlocked => jump_to_next_blocked(app),
        TrayClickAction::RestoreWindow => show_main_window(app),
    }
}

fn jump_to_next_blocked(app: &AppHandle) {
    let payload = app.state::<AppState>().sessions.mutate(|m| {
        let focused = m.focus_next_blocked();
        MutationOutcome {
            changed: focused.is_some(),
            created_id: focused,
            ..MutationOutcome::default()
        }
    });
    let _ = app.emit("session-updated", payload);
    show_main_window(app);
}
