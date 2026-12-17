//! Acceptance tests for `atlasterm_win::tray` (spec 09 §2.3, job 051 criterion 1).
//!
//! Only the pure decision logic is exercised: no `Shell_NotifyIconW` icon is added and no window
//! is created. Tests live in a `tray` module so `cargo test --workspace tray` selects them.
//!
//! Contract assumed by these tests (`crates/atlasterm-win/src/tray.rs`):
//!
//! ```ignore
//! pub const WM_ATLAS_TRAY: u32 = WM_APP + 2;            // Shell_NotifyIconW callback message
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum TrayMouse { LeftClick, RightClick }
//! /// Decodes the callback `lParam` (low word = mouse message): WM_LBUTTONUP → LeftClick,
//! /// WM_RBUTTONUP / WM_CONTEXTMENU → RightClick, anything else → None.
//! pub fn decode_tray_callback(lparam: isize) -> Option<TrayMouse>;
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum TrayAction { Click(atlasterm_core::notify::TrayClickAction), ShowMenu }
//! /// Left click defers to `atlasterm_core::notify::tray_left_click`; right click shows the menu.
//! pub fn tray_action(mouse: TrayMouse, window_shown: bool, blocked: usize) -> TrayAction;
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum CloseAction { HideToTray, Shutdown }
//! /// `WM_CLOSE` on the main window: hide (`SW_HIDE`) when `keep_running_in_tray`, else shut down.
//! pub fn close_action(config: &atlasterm_core::config::AppConfig) -> CloseAction;
//! /// A tray menu selection: `Quit AtlasTerm` always shuts down (graceful_shutdown).
//! pub fn tray_command_close_action(cmd: &atlasterm_core::notify::TrayCommand) -> Option<CloseAction>;
//! ```

mod tray {
    use atlasterm_core::config::AppConfig;
    use atlasterm_core::notify::{tray_left_click, TrayClickAction, TrayCommand};
    use atlasterm_win::tray::{
        close_action, decode_tray_callback, tray_action, tray_command_close_action, CloseAction,
        TrayAction, TrayMouse, WM_ATLAS_TRAY,
    };

    const WM_APP: u32 = 0x8000;
    const WM_CONTEXTMENU: isize = 0x007B;
    const WM_MOUSEMOVE: isize = 0x0200;
    const WM_LBUTTONDOWN: isize = 0x0201;
    const WM_LBUTTONUP: isize = 0x0202;
    const WM_RBUTTONUP: isize = 0x0205;

    fn config(keep_running_in_tray: bool) -> AppConfig {
        AppConfig {
            keep_running_in_tray,
            ..AppConfig::default()
        }
    }

    #[test]
    fn tray_callback_message_is_wm_app_plus_two() {
        assert_eq!(WM_ATLAS_TRAY, WM_APP + 2);
        assert_ne!(WM_ATLAS_TRAY, atlasterm_win::d2d_window::WM_ATLAS_WAKE);
    }

    #[test]
    fn tray_left_click_core_policy() {
        assert_eq!(tray_left_click(true, 2), TrayClickAction::JumpToNextBlocked);
        assert_eq!(tray_left_click(true, 0), TrayClickAction::RestoreWindow);
        assert_eq!(tray_left_click(false, 3), TrayClickAction::RestoreWindow);
        assert_eq!(tray_left_click(false, 0), TrayClickAction::RestoreWindow);
    }

    #[test]
    fn tray_decodes_left_and_right_clicks() {
        assert_eq!(decode_tray_callback(WM_LBUTTONUP), Some(TrayMouse::LeftClick));
        assert_eq!(decode_tray_callback(WM_RBUTTONUP), Some(TrayMouse::RightClick));
        assert_eq!(decode_tray_callback(WM_CONTEXTMENU), Some(TrayMouse::RightClick));
    }

    #[test]
    fn tray_ignores_moves_and_button_down() {
        assert_eq!(decode_tray_callback(WM_MOUSEMOVE), None);
        assert_eq!(decode_tray_callback(WM_LBUTTONDOWN), None);
        assert_eq!(decode_tray_callback(0), None);
    }

    #[test]
    fn tray_decode_uses_low_word_of_lparam() {
        // NOTIFYICON_VERSION_4 packs the icon id into the high word.
        assert_eq!(
            decode_tray_callback((1 << 16) | WM_LBUTTONUP),
            Some(TrayMouse::LeftClick)
        );
        assert_eq!(
            decode_tray_callback((1 << 16) | WM_CONTEXTMENU),
            Some(TrayMouse::RightClick)
        );
    }

    #[test]
    fn tray_left_click_matches_core_policy_for_all_states() {
        for shown in [false, true] {
            for blocked in [0usize, 1, 5] {
                assert_eq!(
                    tray_action(TrayMouse::LeftClick, shown, blocked),
                    TrayAction::Click(tray_left_click(shown, blocked)),
                    "shown={shown} blocked={blocked}"
                );
            }
        }
    }

    #[test]
    fn tray_left_click_jumps_to_blocked_when_shown_otherwise_restores() {
        assert_eq!(
            tray_action(TrayMouse::LeftClick, true, 1),
            TrayAction::Click(TrayClickAction::JumpToNextBlocked)
        );
        assert_eq!(
            tray_action(TrayMouse::LeftClick, false, 1),
            TrayAction::Click(TrayClickAction::RestoreWindow)
        );
        assert_eq!(
            tray_action(TrayMouse::LeftClick, true, 0),
            TrayAction::Click(TrayClickAction::RestoreWindow)
        );
    }

    #[test]
    fn tray_right_click_always_shows_menu() {
        for shown in [false, true] {
            for blocked in [0usize, 2] {
                assert_eq!(
                    tray_action(TrayMouse::RightClick, shown, blocked),
                    TrayAction::ShowMenu
                );
            }
        }
    }

    #[test]
    fn tray_keep_running_hides_window_on_close() {
        assert_eq!(close_action(&config(true)), CloseAction::HideToTray);
    }

    #[test]
    fn tray_close_without_keep_running_shuts_down() {
        assert_eq!(close_action(&config(false)), CloseAction::Shutdown);
        // The shipped default is to quit on close.
        assert_eq!(close_action(&AppConfig::default()), CloseAction::Shutdown);
    }

    #[test]
    fn tray_quit_shuts_down_even_when_keep_running_in_tray() {
        assert_eq!(close_action(&config(true)), CloseAction::HideToTray);
        assert_eq!(
            tray_command_close_action(&TrayCommand::Quit),
            Some(CloseAction::Shutdown)
        );
    }

    #[test]
    fn tray_other_commands_do_not_close() {
        for cmd in [
            TrayCommand::Open,
            TrayCommand::NextBlocked,
            TrayCommand::NewAgent,
            TrayCommand::Settings,
            TrayCommand::Agent("pane-1".into()),
        ] {
            assert_eq!(tray_command_close_action(&cmd), None, "{cmd:?}");
        }
    }
}
