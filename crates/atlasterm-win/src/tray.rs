//! Native Win32 system tray icon (`Shell_NotifyIconW`, spec 09 §2.3).
//!
//! The menu and tooltip come from `atlasterm_core::notify::tray_model`. This module adds
//! the pure decisions the window procedure needs — what a tray callback means
//! ([`decode_tray_callback`], [`tray_action`]), how tray menu rows map to Win32 item ids
//! ([`tray_menu_item_id`] / [`tray_command_for_id`]) and whether `WM_CLOSE` hides or
//! closes the main window ([`close_action`]) — plus the `#[cfg(windows)]` icon wrapper.

use atlasterm_core::config::AppConfig;
pub use atlasterm_core::notify::{
    build_tray_menu, tray_left_click, TrayClickAction, TrayCommand, TrayEntry,
};

/// `WM_APP` (0x8000) + 2: callback message the tray icon posts to the main window.
pub const WM_ATLAS_TRAY: u32 = 0x8000 + 2;

/// First Win32 item id used for tray menu rows (kept apart from [`crate::menus::MENU_ID_BASE`]).
pub const TRAY_MENU_ID_BASE: u32 = 0x7000;

const WM_CONTEXTMENU: u32 = 0x007B;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const NIN_SELECT: u32 = 0x0400;
const NIN_KEYSELECT: u32 = 0x0401;

/// Mouse/keyboard event delivered through [`WM_ATLAS_TRAY`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMouse {
    LeftClick,
    RightClick,
}

/// Decodes the callback `lParam` (low word is the mouse/notification message):
/// `WM_LBUTTONUP` → left click, `WM_RBUTTONUP` / `WM_CONTEXTMENU` → right click.
pub fn decode_tray_callback(lparam: isize) -> Option<TrayMouse> {
    match (lparam as u32) & 0xFFFF {
        WM_LBUTTONUP | NIN_SELECT | NIN_KEYSELECT => Some(TrayMouse::LeftClick),
        WM_RBUTTONUP | WM_CONTEXTMENU => Some(TrayMouse::RightClick),
        _ => None,
    }
}

/// What the window should do for a tray callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// Left click: [`tray_left_click`] (restore, or jump to next blocked when shown).
    Click(TrayClickAction),
    /// Right click: show `build_tray_menu(&session)` as a native popup.
    ShowMenu,
}

/// Left click defers to [`tray_left_click`]; right click shows the menu.
pub fn tray_action(mouse: TrayMouse, window_shown: bool, blocked: usize) -> TrayAction {
    match mouse {
        TrayMouse::LeftClick => TrayAction::Click(tray_left_click(window_shown, blocked)),
        TrayMouse::RightClick => TrayAction::ShowMenu,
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

/// How the main window goes away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// `ShowWindow(SW_HIDE)`; panes keep running in the tray.
    HideToTray,
    /// Close the window and shut down (`graceful_shutdown`).
    Shutdown,
}

/// `WM_CLOSE` on the main window: hide when `keep_running_in_tray`, else shut down.
pub fn close_action(config: &AppConfig) -> CloseAction {
    if config.keep_running_in_tray {
        CloseAction::HideToTray
    } else {
        CloseAction::Shutdown
    }
}

/// A tray menu selection: *Quit AtlasTerm* always shuts down, whatever
/// `keep_running_in_tray` says; other rows do not close anything.
pub fn tray_command_close_action(cmd: &TrayCommand) -> Option<CloseAction> {
    matches!(cmd, TrayCommand::Quit).then_some(CloseAction::Shutdown)
}

#[cfg(windows)]
pub use win32::*;

#[cfg(windows)]
mod win32 {
    use super::{tray_command_for_id, tray_menu_item_id, TrayCommand, TrayEntry, WM_ATLAS_TRAY};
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
        /// Adds the icon (`NIM_ADD`) with callback [`WM_ATLAS_TRAY`]. A null `icon`
        /// falls back to the stock application icon.
        pub fn add(hwnd: isize, uid: u32, icon: Option<isize>, tooltip: &str) -> Result<Self> {
            let icon = match icon {
                Some(h) => HICON(h as *mut _),
                None => unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default(),
            };
            let tray = Self { hwnd, uid, icon };
            let mut data = tray.base_data();
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.uCallbackMessage = WM_ATLAS_TRAY;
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
            data.uCallbackMessage = WM_ATLAS_TRAY;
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
        assert_eq!(tray_command_for_id(&entries, tray_menu_item_id(3)), Some(TrayCommand::Quit));
        assert_eq!(tray_command_for_id(&entries, tray_menu_item_id(0)), None);
        assert_eq!(
            tray_command_for_id(&entries, tray_menu_item_id(2)),
            Some(TrayCommand::Agent("p1".into()))
        );
        assert_eq!(tray_command_for_id(&entries, 1), None);
    }

    #[test]
    fn close_action_hides_to_tray_only_when_keep_running_in_tray() {
        let keep = AppConfig {
            keep_running_in_tray: true,
            ..AppConfig::default()
        };
        assert_eq!(close_action(&keep), CloseAction::HideToTray);
        let close = AppConfig {
            keep_running_in_tray: false,
            ..AppConfig::default()
        };
        assert_eq!(close_action(&close), CloseAction::Shutdown);
        assert_eq!(close_action(&AppConfig::default()), CloseAction::Shutdown);
    }
}
