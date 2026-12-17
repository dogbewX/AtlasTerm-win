//! System tray behaviour for the native shell (spec 05 / spec 09 §2.3). The menu and tooltip
//! model comes from `atlasterm_core::notify::tray_model`; the `Shell_NotifyIconW` icon itself
//! lives in `atlasterm_win::tray`. This module turns tray clicks and menu rows into session
//! changes and tells the window what to do next.

use atlasterm_core::notify::{summarize, tray_left_click, TrayClickAction, TrayCommand};
use atlasterm_core::session::MutationOutcome;

use crate::api_host::UiEventSink;
use crate::AppState;

/// `uID` of the main tray icon.
pub const TRAY_ID: u32 = 1;

/// What the main window must do after a tray interaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayOutcome {
    /// Nothing visible to do.
    None,
    /// Unminimize, show and focus the main window.
    ShowWindow,
    /// Show the window, then open the New Agent flow.
    NewAgent,
    /// Show the window, then open Settings.
    OpenSettings,
    /// Run `graceful_shutdown` and exit (whatever `keep_running_in_tray` says).
    Quit,
}

/// Left click: restore the window, or jump to the next blocked agent when it is already shown.
pub fn handle_left_click(state: &AppState, ui: &dyn UiEventSink, window_shown: bool) -> TrayOutcome {
    let blocked = summarize(&state.sessions.snapshot().session).blocked;
    match tray_left_click(window_shown, blocked) {
        TrayClickAction::JumpToNextBlocked => jump_to_next_blocked(state, ui),
        TrayClickAction::RestoreWindow => TrayOutcome::ShowWindow,
    }
}

/// Applies a tray menu row chosen from `build_tray_menu(&session)`.
pub fn handle_tray_command(state: &AppState, ui: &dyn UiEventSink, cmd: TrayCommand) -> TrayOutcome {
    match cmd {
        TrayCommand::Agent(pane_id) => {
            let payload = state.sessions.mutate(|m| MutationOutcome {
                changed: m.focus_pane(&pane_id),
                ..MutationOutcome::default()
            });
            ui.emit_session_updated(&payload);
            TrayOutcome::ShowWindow
        }
        TrayCommand::NextBlocked => jump_to_next_blocked(state, ui),
        TrayCommand::NewAgent => TrayOutcome::NewAgent,
        TrayCommand::Open => TrayOutcome::ShowWindow,
        TrayCommand::Settings => TrayOutcome::OpenSettings,
        TrayCommand::Quit => TrayOutcome::Quit,
    }
}

/// Focuses the next blocked agent pane and shows the window.
pub fn jump_to_next_blocked(state: &AppState, ui: &dyn UiEventSink) -> TrayOutcome {
    let payload = state.sessions.mutate(|m| {
        let focused = m.focus_next_blocked();
        MutationOutcome {
            changed: focused.is_some(),
            created_id: focused,
            ..MutationOutcome::default()
        }
    });
    ui.emit_session_updated(&payload);
    TrayOutcome::ShowWindow
}
