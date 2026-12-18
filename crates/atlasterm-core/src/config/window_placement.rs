//! Main-window placement persisted in `config.json` (`window_placement`).
//!
//! The rect is the window's normal (restored) bounds in screen pixels, kept even while the
//! window is maximized so un-maximizing returns to it. Validation against the live monitor
//! layout is pure: the Win32 layer passes in the monitor work areas it enumerated.

use serde::{Deserialize, Serialize};

/// Smallest window size restored from disk (pixels).
pub const MIN_WINDOW_WIDTH: i32 = 480;
pub const MIN_WINDOW_HEIGHT: i32 = 320;

/// Saved main-window bounds (screen pixels) plus the maximized flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowPlacementConfig {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    #[serde(default)]
    pub maximized: bool,
}

/// A screen rectangle in pixels (a monitor work area).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl ScreenRect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.width)
    }

    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.height)
    }

    /// Overlapping area with `other` in square pixels (0 when disjoint).
    pub fn intersection_area(&self, other: &ScreenRect) -> i64 {
        let w = i64::from(self.right().min(other.right())) - i64::from(self.x.max(other.x));
        let h = i64::from(self.bottom().min(other.bottom())) - i64::from(self.y.max(other.y));
        if w <= 0 || h <= 0 {
            0
        } else {
            w * h
        }
    }
}

/// Source of the current monitor layout (Win32 `EnumDisplayMonitors` in production).
pub trait MonitorLayout {
    /// Work areas of every attached monitor.
    fn work_areas(&self) -> Vec<ScreenRect>;
    /// Work area of the primary monitor (`SPI_GETWORKAREA`).
    fn primary_work_area(&self) -> ScreenRect;
}

impl WindowPlacementConfig {
    pub fn rect(&self) -> ScreenRect {
        ScreenRect::new(self.x, self.y, self.width, self.height)
    }

    /// Returns a placement that is visible on the given layout.
    ///
    /// * A placement fully inside a work area is returned unchanged.
    /// * One that overlaps a monitor is moved (and shrunk if needed) into the work area it
    ///   overlaps most.
    /// * One that overlaps no monitor (e.g. its monitor was unplugged) falls back to the
    ///   primary work area.
    ///
    /// The maximized flag is always preserved.
    pub fn clamp_to(&self, monitors: &[ScreenRect], primary: ScreenRect) -> Self {
        let rect = self.rect();
        let target = monitors
            .iter()
            .map(|m| (rect.intersection_area(m), *m))
            .filter(|(area, _)| *area > 0)
            .max_by_key(|(area, _)| *area)
            .map(|(_, m)| m)
            .unwrap_or(primary);
        self.fit_into(target)
    }

    /// [`Self::clamp_to`] with the layout read from a [`MonitorLayout`].
    pub fn clamp_with(&self, layout: &dyn MonitorLayout) -> Self {
        self.clamp_to(&layout.work_areas(), layout.primary_work_area())
    }

    fn fit_into(&self, area: ScreenRect) -> Self {
        let area_w = area.width.max(1);
        let area_h = area.height.max(1);
        let width = self.width.max(MIN_WINDOW_WIDTH).min(area_w);
        let height = self.height.max(MIN_WINDOW_HEIGHT).min(area_h);
        let x = self.x.clamp(area.x, area.x.saturating_add(area_w - width));
        let y = self.y.clamp(area.y, area.y.saturating_add(area_h - height));
        Self {
            x,
            y,
            width,
            height,
            maximized: self.maximized,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: ScreenRect = ScreenRect::new(0, 0, 1920, 1040);
    const SECOND: ScreenRect = ScreenRect::new(1920, 0, 2560, 1400);

    fn placement(x: i32, y: i32, w: i32, h: i32) -> WindowPlacementConfig {
        WindowPlacementConfig {
            x,
            y,
            width: w,
            height: h,
            maximized: false,
        }
    }

    #[test]
    fn partially_off_screen_moves_inside_the_overlapping_monitor() {
        let p = placement(1700, 900, 800, 600).clamp_to(&[PRIMARY], PRIMARY);
        assert_eq!(p, placement(1120, 440, 800, 600));
    }

    #[test]
    fn oversized_window_shrinks_to_the_work_area() {
        let p = placement(-50, -50, 4000, 3000).clamp_to(&[PRIMARY], PRIMARY);
        assert_eq!(p, placement(0, 0, 1920, 1040));
    }

    #[test]
    fn picks_the_monitor_with_the_largest_overlap() {
        let p = placement(1800, 100, 1000, 700).clamp_to(&[PRIMARY, SECOND], PRIMARY);
        assert_eq!(p, placement(1920, 100, 1000, 700));
    }
}
