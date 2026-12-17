//! Native Win32 system tray icon (`Shell_NotifyIconW`, spec 09 §2.3).
//!
//! The menu and tooltip come from `atlasterm_core::notify::tray_model`. This module adds
//! the pure decisions the window procedure needs — what a tray callback means
//! ([`tray_callback_action`]), how tray menu rows map to Win32 item ids
//! ([`tray_menu_item_id`] / [`tray_command_for_id`]) and whether `WM_CLOSE` hides or
//! closes the main window ([`close_decision`]) — plus the `#[cfg(windows)]` icon wrapper.

pub use atlasterm_core::notify::{
    build_tray_menu, tray_left_click, TrayClickAction, TrayCommand, TrayEntry,
};

/// `WM_APP` (0x8000) + 2: callback message the tray icon posts to the main window.
pub const WM_TRAY_CALLBACK: u32 = 0x8000 + 2;

/// First Win32 item id used for tray menu rows (kept apart from [`crate::menus::MENU_ID_BASE`]).
pub const TRAY_MENU_ID_BASE: u32 = 0x7000;

const WM_CONTEXTMENU: u32 = 0x007B;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const NIN_SELECT: u32 = 0x0400;
const NIN_KEYSELECT: u32 = 0x0401;

/// Mouse/keyboard event delivered through [`WM_TRAY_CALLBACK`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMouseEvent {
    LeftClick,
    RightClick,
}

impl TrayMouseEvent {
    /// Decodes the callback `lParam` (low word is the mouse/notification message).
    pub fn from_lparam(lparam: isize) -> Option<Self> {
        match (lparam as u32) & 0xFFFF {
            WM_LBUTTONUP | NIN_SELECT | NIN_KEYSELECT => Some(Self::LeftClick),
            WM_RBUTTONUP | WM_CONTEXTMENU => Some(Self::RightClick),
            _ => None,
        }
    }
}

/// What the window should do for a tray callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCallbackAction {
    RestoreWindow,
    JumpToNextBlocked,
    ShowMenu,
}

/// Left click → [`tray_left_click`] (restore, or jump to next blocked when shown);
/// right click → show the native tray menu.
pub fn tray_callback_action(
    event: TrayMouseEvent,
    window_shown: bool,
    blocked: usize,
) -> TrayCallbackAction {
    match event {
        TrayMouseEvent::RightClick => TrayCallbackAction::ShowMenu,
        TrayMouseEvent::LeftClick => match tray_left_click(window_shown, blocked) {
            TrayClickAction::JumpToNextBlocked => TrayCallbackAction::JumpToNextBlocked,
            TrayClickAction::RestoreWindow => TrayCallbackAction::RestoreWindow,
        },
    }
}

/// Win32 item id of the tray menu row at `index`.
pub fn tray_menu_item_id(index: usize) -> u32 {
    TRAY_MENU_ID_BASE + index as u32
}

/// Maps a chosen Win32 item id back to the [`TrayCommand`] of the row it was built from.
pub fn tray_command_for_id(entries: &[TrayEntry], id: u32) -> Option<TrayCommand> {
    let index = id.checked_sub(TRAY_MENU_ID_BASE)? as usize;
    match entries.get(index)? {
        TrayEntry::Agent { id, .. } | TrayEntry::Action { id, .. } => TrayCommand::from_menu_id(id),
        TrayEntry::Info(_) | TrayEntry::Separator => None,
    }
}

/// What `WM_CLOSE` on the main window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseDecision {
    /// `ShowWindow(SW_HIDE)`; panes keep running in the tray.
    HideToTray,
    /// Close the window and shut down (`graceful_shutdown`).
    Exit,
}

/// Honours `AppConfig.keep_running_in_tray` for `WM_CLOSE`. *Quit AtlasTerm* in the tray
/// menu always exits regardless of this setting.
pub fn close_decision(keep_running_in_tray: bool) -> CloseDecision {
    if keep_running_in_tray {
        CloseDecision::HideToTray
    } else {
        CloseDecision::Exit
    }
}

#[cfg(windows)]
pub use win32::*;

#[cfg(windows)]
mod win32 {
    use super::{tray_command_for_id, tray_menu_item_id, TrayCommand, TrayEntry, WM_TRAY_CALLBACK};
    use anyhow::{bail, Result};
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, IsIconic, IsWindowVisible, LoadIconW, ShowWindow, HICON, IDI_APPLICATION,
        SetForegroundWindow, SW_HIDE, SW_RESTORE, SW_SHOW,
    };

    use crate::menus::{track_raw_popup_id, RawMenuItem};

    /// The always-present notification-area icon. Removed (`NIM_DELETE`) on drop.
    pub struct TrayIcon {
        hwnd: isize,
        uid: u32,
        icon: HICON,
    }

    fn fill_tip(data: &mut NOTIFYICONDATAW, tip: &str) {
        let wide: Vec<u16> = tip.encode_utf16().take(data.szTip.len() - 1).collect();
        data.szTip = [0; 128];
        data.szTip[..wide.len()].copy_from_slice(&wide);
    }

    impl TrayIcon {
        /// Adds the icon (`NIM_ADD`) with callback [`WM_TRAY_CALLBACK`]. A null `icon`
        /// falls back to the stock application icon.
        pub fn add(hwnd: isize, uid: u32, icon: Option<isize>, tooltip: &str) -> Result<Self> {
            let icon = match icon {
                Some(h) => HICON(h as *mut _),
                None => unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default(),
            };
            let tray = Self { hwnd, uid, icon };
            let mut data = tray.base_data();
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.uCallbackMessage = WM_TRAY_CALLBACK;
            data.hIcon = icon;
            fill_tip(&mut data, tooltip);
            if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
                bail!("Shell_NotifyIconW(NIM_ADD) failed");
            }
            Ok(tray)
        }

        fn base_data(&self) -> NOTIFYICONDATAW {
            NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: HWND(self.hwnd as *mut _),
                uID: self.uid,
                ..Default::default()
            }
        }

        /// Updates the tooltip (`NIM_MODIFY`).
        pub fn set_tooltip(&self, tooltip: &str) -> Result<()> {
            let mut data = self.base_data();
            data.uFlags = NIF_TIP;
            fill_tip(&mut data, tooltip);
            if !unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool() {
                bail!("Shell_NotifyIconW(NIM_MODIFY) failed");
            }
            Ok(())
        }

        /// Re-adds the icon after Explorer restarts (`TaskbarCreated`).
        pub fn readd(&self, tooltip: &str) -> Result<()> {
            let mut data = self.base_data();
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.uCallbackMessage = WM_TRAY_CALLBACK;
            data.hIcon = self.icon;
            fill_tip(&mut data, tooltip);
            if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
                bail!("Shell_NotifyIconW(NIM_ADD) failed");
            }
            Ok(())
        }

        /// Removes the icon (`NIM_DELETE`). Also done on drop.
        pub fn delete(&self) {
            let data = self.base_data();
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            }
        }

        /// Shows `entries` (from `build_tray_menu`) at the cursor as a native popup after
        /// `SetForegroundWindow`, returning the chosen command.
        pub fn show_menu(&self, entries: &[TrayEntry]) -> Result<Option<TrayCommand>> {
            let mut pt = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
            }
            let chosen = track_raw_popup_id(self.hwnd, &tray_menu_entries(entries), pt.x, pt.y)?;
            Ok(chosen.and_then(|id| tray_command_for_id(entries, id)))
        }
    }

    impl Drop for TrayIcon {
        fn drop(&mut self) {
            self.delete();
        }
    }

    /// Converts the tray model to popup entries whose ids come from [`tray_menu_item_id`].
    /// Tray rows are not `MenuCommand`s, so they go through the raw-id popup builder.
    fn tray_menu_entries(entries: &[TrayEntry]) -> Vec<RawMenuItem> {
        entries
            .iter()
            .enumerate()
            .map(|(idx, e)| match e {
                TrayEntry::Separator => RawMenuItem::Separator,
                TrayEntry::Info(text) => RawMenuItem::Item {
                    id: tray_menu_item_id(idx),
                    label: text.clone(),
                    enabled: false,
                },
                TrayEntry::Agent { label, .. } => RawMenuItem::Item {
                    id: tray_menu_item_id(idx),
                    label: label.clone(),
                    enabled: true,
                },
                TrayEntry::Action { label, enabled, .. } => RawMenuItem::Item {
                    id: tray_menu_item_id(idx),
                    label: label.clone(),
                    enabled: *enabled,
                },
            })
            .collect()
    }

    /// True when the window is visible and not minimized (`tray_left_click` input).
    pub fn window_shown(hwnd: isize) -> bool {
        let hwnd = HWND(hwnd as *mut _);
        unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
    }

    /// Unminimizes, shows and focuses the main window.
    pub fn restore_window(hwnd: isize) {
        let hwnd = HWND(hwnd as *mut _);
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }

    /// Hides the main window to the tray (`SW_HIDE`).
    pub fn hide_window(hwnd: isize) {
        unsafe {
            let _ = ShowWindow(HWND(hwnd as *mut _), SW_HIDE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_message_is_wm_app_plus_two() {
        assert_eq!(WM_TRAY_CALLBACK, 0x8002);
    }

    #[test]
    fn left_click_restores_or_jumps_to_blocked() {
        let left = TrayMouseEvent::LeftClick;
        assert_eq!(tray_callback_action(left, false, 2), TrayCallbackAction::RestoreWindow);
        assert_eq!(tray_callback_action(left, true, 0), TrayCallbackAction::RestoreWindow);
        assert_eq!(tray_callback_action(left, true, 1), TrayCallbackAction::JumpToNextBlocked);
        assert_eq!(
            tray_callback_action(TrayMouseEvent::RightClick, true, 1),
            TrayCallbackAction::ShowMenu
        );
    }

    #[test]
    fn decodes_callback_lparam() {
        assert_eq!(TrayMouseEvent::from_lparam(0x0202), Some(TrayMouseEvent::LeftClick));
        assert_eq!(TrayMouseEvent::from_lparam(0x0205), Some(TrayMouseEvent::RightClick));
        assert_eq!(TrayMouseEvent::from_lparam(0x007B), Some(TrayMouseEvent::RightClick));
        assert_eq!(TrayMouseEvent::from_lparam(0x0200), None);
    }

    #[test]
    fn close_hides_only_when_keep_running_in_tray() {
        assert_eq!(close_decision(true), CloseDecision::HideToTray);
        assert_eq!(close_decision(false), CloseDecision::Exit);
    }

    #[test]
    fn tray_menu_ids_map_back_to_commands() {
        let entries = vec![
            TrayEntry::Info("0 blocked".into()),
            TrayEntry::Separator,
            TrayEntry::Agent {
                id: TrayCommand::Agent("p1".into()).menu_id(),
                label: "Blocked · Claude".into(),
            },
            TrayEntry::Action {
                id: TrayCommand::Quit.menu_id(),
                label: "Quit AtlasTerm".into(),
                enabled: true,
            },
        ];
        let quit = entries
            .iter()
            .position(|e| matches!(e, TrayEntry::Action { id, .. } if id == "quit"))
            .unwrap();
        assert_eq!(
            tray_command_for_id(&entries, tray_menu_item_id(quit)),
            Some(TrayCommand::Quit)
        );
        assert_eq!(tray_command_for_id(&entries, tray_menu_item_id(0)), None);
        assert_eq!(
            tray_command_for_id(&entries, tray_menu_item_id(2)),
            Some(TrayCommand::Agent("p1".into()))
        );
        assert_eq!(tray_command_for_id(&entries, 1), None);
    }
}
