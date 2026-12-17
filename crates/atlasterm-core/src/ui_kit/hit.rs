//! Per-frame hit regions, pointer resolution and press-and-hold tracking.
//!
//! All time values are injected milliseconds (`now_ms`) from the host; this
//! module never reads a clock.

use super::geometry::{Point, Rect};

/// Max interval between two left clicks on the same region to form a double-click.
pub const DOUBLE_CLICK_MS: u64 = 500;
/// Max pointer travel between the two clicks of a double-click.
pub const DOUBLE_CLICK_DISTANCE: f32 = 4.0;
/// Press-and-hold duration.
pub const HOLD_DURATION_MS: u64 = 3_000;
/// Pointer travel from the press point that cancels a hold.
pub const HOLD_CANCEL_DISTANCE: f32 = 4.0;

/// Stable identifier of an interactive region, chosen by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HitId(pub u64);

/// Cursor to show while hovering a region; the window host maps it to `IDC_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CursorShape {
    #[default]
    Arrow,
    Hand,
    IBeam,
    ResizeHorizontal,
    ResizeVertical,
    Move,
    NotAllowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HitRegion {
    pub id: HitId,
    pub rect: Rect,
    pub cursor: CursorShape,
    pub tooltip: Option<String>,
}

/// Resolved pointer interaction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HitEvent {
    /// Left button pressed and released over the same region.
    Click(HitId),
    /// Second left click on the same region within [`DOUBLE_CLICK_MS`].
    DoubleClick(HitId),
    /// Right button pressed and released over the same region.
    RightClick(HitId),
    /// Left-button drag of the pressed region. `total` is measured from the
    /// press point, `delta` from the previous pointer position.
    Drag {
        id: HitId,
        total: Point,
        delta: Point,
    },
}

#[derive(Debug, Clone, Copy)]
struct Press {
    id: HitId,
    button: MouseButton,
    origin: Point,
}

#[derive(Debug, Clone, Copy)]
struct LastClick {
    id: HitId,
    at_ms: u64,
    pos: Point,
}

/// Regions registered during the current frame's layout pass plus pointer state.
///
/// Regions registered later sit on top: hit-testing picks the last match.
#[derive(Debug, Default)]
pub struct HitRegistry {
    regions: Vec<HitRegion>,
    pointer: Option<Point>,
    press: Option<Press>,
    last_click: Option<LastClick>,
}

impl HitRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drop all regions; call at the start of each layout pass. Pointer and
    /// press state persist across frames.
    pub fn begin_frame(&mut self) {
        self.regions.clear();
    }

    pub fn register(&mut self, id: HitId, rect: Rect, cursor: CursorShape) {
        self.regions.push(HitRegion {
            id,
            rect,
            cursor,
            tooltip: None,
        });
    }

    pub fn register_with_tooltip(
        &mut self,
        id: HitId,
        rect: Rect,
        cursor: CursorShape,
        tooltip: impl Into<String>,
    ) {
        self.regions.push(HitRegion {
            id,
            rect,
            cursor,
            tooltip: Some(tooltip.into()),
        });
    }

    pub fn regions(&self) -> &[HitRegion] {
        &self.regions
    }

    pub fn region(&self, id: HitId) -> Option<&HitRegion> {
        self.regions.iter().rev().find(|r| r.id == id)
    }

    /// Topmost (last-registered) region containing `p`.
    pub fn hit_test(&self, p: Point) -> Option<&HitRegion> {
        self.regions.iter().rev().find(|r| r.rect.contains(p))
    }

    pub fn pointer(&self) -> Option<Point> {
        self.pointer
    }

    /// Region under the last known pointer position.
    pub fn hovered(&self) -> Option<HitId> {
        self.pointer.and_then(|p| self.hit_test(p)).map(|r| r.id)
    }

    pub fn is_hovered(&self, id: HitId) -> bool {
        self.hovered() == Some(id)
    }

    /// Region currently held down by any button.
    pub fn pressed(&self) -> Option<HitId> {
        self.press.map(|p| p.id)
    }

    /// Pressed and still under the pointer (the "active" visual state).
    pub fn is_active(&self, id: HitId) -> bool {
        self.pressed() == Some(id) && self.is_hovered(id)
    }

    /// Cursor for the hovered region; while dragging, the pressed region's cursor.
    pub fn cursor(&self) -> CursorShape {
        let id = self.pressed().or_else(|| self.hovered());
        id.and_then(|id| self.region(id))
            .map(|r| r.cursor)
            .unwrap_or_default()
    }

    pub fn tooltip(&self) -> Option<&str> {
        if self.press.is_some() {
            return None;
        }
        self.pointer
            .and_then(|p| self.hit_test(p))
            .and_then(|r| r.tooltip.as_deref())
    }

    pub fn pointer_move(&mut self, pos: Point) -> Option<HitEvent> {
        let prev = self.pointer.replace(pos);
        let press = self.press?;
        if press.button != MouseButton::Left {
            return None;
        }
        let prev = prev.unwrap_or(press.origin);
        Some(HitEvent::Drag {
            id: press.id,
            total: Point::new(pos.x - press.origin.x, pos.y - press.origin.y),
            delta: Point::new(pos.x - prev.x, pos.y - prev.y),
        })
    }

    /// Pointer left the window (`WM_MOUSELEAVE`).
    pub fn pointer_leave(&mut self) {
        if self.press.is_none() {
            self.pointer = None;
        }
    }

    /// Button down; returns the pressed region, if any.
    pub fn pointer_down(&mut self, pos: Point, button: MouseButton) -> Option<HitId> {
        self.pointer = Some(pos);
        let id = self.hit_test(pos)?.id;
        self.press = Some(Press {
            id,
            button,
            origin: pos,
        });
        Some(id)
    }

    /// Button up; resolves click / double-click / right-click.
    pub fn pointer_up(&mut self, pos: Point, button: MouseButton, now_ms: u64) -> Option<HitEvent> {
        self.pointer = Some(pos);
        let press = self.press.take()?;
        if press.button != button {
            self.press = Some(press);
            return None;
        }
        let over = self.hit_test(pos).map(|r| r.id);
        if over != Some(press.id) {
            return None;
        }
        match button {
            MouseButton::Left => {
                let is_double = self.last_click.is_some_and(|c| {
                    c.id == press.id
                        && now_ms.saturating_sub(c.at_ms) <= DOUBLE_CLICK_MS
                        && c.pos.distance_to(pos) <= DOUBLE_CLICK_DISTANCE
                });
                if is_double {
                    self.last_click = None;
                    Some(HitEvent::DoubleClick(press.id))
                } else {
                    self.last_click = Some(LastClick {
                        id: press.id,
                        at_ms: now_ms,
                        pos,
                    });
                    Some(HitEvent::Click(press.id))
                }
            }
            MouseButton::Right => Some(HitEvent::RightClick(press.id)),
            MouseButton::Middle => None,
        }
    }

    /// Abort any press (capture lost, focus lost).
    pub fn cancel_press(&mut self) {
        self.press = None;
    }
}

/// Result of polling a [`HoldTracker`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HoldStatus {
    Idle,
    Holding(f32),
    Completed,
}

/// 3-second press-and-hold progress, driven by injected time.
#[derive(Debug, Clone)]
pub struct HoldTracker {
    duration_ms: u64,
    start: Option<(u64, Point)>,
    fired: bool,
}

impl Default for HoldTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl HoldTracker {
    pub fn new() -> Self {
        Self::with_duration(HOLD_DURATION_MS)
    }

    pub fn with_duration(duration_ms: u64) -> Self {
        Self {
            duration_ms: duration_ms.max(1),
            start: None,
            fired: false,
        }
    }

    pub fn press(&mut self, pos: Point, now_ms: u64) {
        self.start = Some((now_ms, pos));
        self.fired = false;
    }

    /// Pointer moved; returns `true` when this move cancelled the hold.
    pub fn pointer_move(&mut self, pos: Point) -> bool {
        match self.start {
            Some((_, origin)) if origin.distance_to(pos) > HOLD_CANCEL_DISTANCE => {
                self.cancel();
                true
            }
            _ => false,
        }
    }

    pub fn release(&mut self) {
        self.cancel();
    }

    pub fn cancel(&mut self) {
        self.start = None;
        self.fired = false;
    }

    pub fn is_active(&self) -> bool {
        self.start.is_some()
    }

    /// Progress in `[0, 1]`; `0` when idle.
    pub fn progress(&self, now_ms: u64) -> f32 {
        match self.start {
            Some((t0, _)) => {
                (now_ms.saturating_sub(t0) as f64 / self.duration_ms as f64).clamp(0.0, 1.0) as f32
            }
            None => 0.0,
        }
    }

    pub fn is_complete(&self, now_ms: u64) -> bool {
        self.start.is_some() && self.progress(now_ms) >= 1.0
    }

    /// `Completed` is reported once per press; later polls return `Idle`
    /// until the next press.
    pub fn poll(&mut self, now_ms: u64) -> HoldStatus {
        if self.start.is_none() || self.fired {
            return HoldStatus::Idle;
        }
        if self.is_complete(now_ms) {
            self.fired = true;
            return HoldStatus::Completed;
        }
        HoldStatus::Holding(self.progress(now_ms))
    }

    /// Milliseconds until completion (for scheduling a one-shot timer).
    pub fn remaining_ms(&self, now_ms: u64) -> Option<u64> {
        self.start
            .map(|(t0, _)| (t0 + self.duration_ms).saturating_sub(now_ms))
    }
}
