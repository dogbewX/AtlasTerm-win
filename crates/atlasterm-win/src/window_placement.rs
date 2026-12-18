//! Win32 side of main-window placement persistence (spec 11).
//!
//! [`capture`] reads the window's normal bounds and maximized state with
//! `GetWindowPlacement`; [`restore`] validates a saved placement with
//! `MonitorFromRect(.., MONITOR_DEFAULTTONULL)`, clamps it with the pure
//! [`WindowPlacementConfig::clamp_to`] (falling back to the primary work area from
//! `SystemParametersInfoW(SPI_GETWORKAREA)`) and applies it with `SetWindowPlacement`.

use atlasterm_core::config::{MonitorLayout, ScreenRect, WindowPlacementConfig};

#[cfg(windows)]
pub use win::{capture, restore, Win32Monitors};

#[cfg(windows)]
mod win {
    use super::*;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, MonitorFromRect, HDC, HMONITOR, MONITORINFO,
        MONITOR_DEFAULTTONULL,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, IsZoomed, SetWindowPlacement, SystemParametersInfoW, SPI_GETWORKAREA,
        SW_HIDE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOWPLACEMENT,
    };

    fn to_screen(r: RECT) -> ScreenRect {
        ScreenRect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
    }

    fn to_rect(p: &WindowPlacementConfig) -> RECT {
        RECT {
            left: p.x,
            top: p.y,
            right: p.x.saturating_add(p.width),
            bottom: p.y.saturating_add(p.height),
        }
    }

    /// The live monitor layout.
    pub struct Win32Monitors;

    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _hdc: HDC,
        _clip: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let areas = &mut *(data.0 as *mut Vec<ScreenRect>);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            areas.push(to_screen(info.rcWork));
        }
        BOOL(1)
    }

    impl MonitorLayout for Win32Monitors {
        fn work_areas(&self) -> Vec<ScreenRect> {
            let mut areas: Vec<ScreenRect> = Vec::new();
            unsafe {
                let _ = EnumDisplayMonitors(
                    None,
                    None,
                    Some(collect),
                    LPARAM(&mut areas as *mut Vec<ScreenRect> as isize),
                );
            }
            areas
        }

        fn primary_work_area(&self) -> ScreenRect {
            let mut rect = RECT::default();
            let ok = unsafe {
                SystemParametersInfoW(
                    SPI_GETWORKAREA,
                    0,
                    Some(&mut rect as *mut RECT as *mut _),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                )
            };
            if ok.is_ok() && rect.right > rect.left && rect.bottom > rect.top {
                to_screen(rect)
            } else {
                ScreenRect::new(0, 0, 1280, 800)
            }
        }
    }

    /// Reads the window's normal bounds and maximized state.
    pub fn capture(hwnd: isize) -> Option<WindowPlacementConfig> {
        let hwnd = HWND(hwnd as *mut _);
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        unsafe { GetWindowPlacement(hwnd, &mut wp).ok()? };
        let r = wp.rcNormalPosition;
        if r.right <= r.left || r.bottom <= r.top {
            return None;
        }
        Some(WindowPlacementConfig {
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
            maximized: unsafe { IsZoomed(hwnd).as_bool() },
        })
    }

    /// Applies a saved placement to a hidden window and returns the placement used. The caller
    /// shows the window afterwards (maximized when `maximized` is set).
    pub fn restore(hwnd: isize, saved: &WindowPlacementConfig) -> WindowPlacementConfig {
        let layout = Win32Monitors;
        let on_a_monitor = unsafe { !MonitorFromRect(&to_rect(saved), MONITOR_DEFAULTTONULL).is_invalid() };
        let placement = if on_a_monitor {
            saved.clamp_with(&layout)
        } else {
            // Its monitor is gone: put it on the primary work area.
            saved.clamp_to(&[], layout.primary_work_area())
        };
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let hwnd = HWND(hwnd as *mut _);
        unsafe {
            if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                wp.showCmd = SW_HIDE.0 as u32;
                wp.rcNormalPosition = to_rect(&placement);
                let _ = SetWindowPlacement(hwnd, &wp);
            }
        }
        placement
    }
}
