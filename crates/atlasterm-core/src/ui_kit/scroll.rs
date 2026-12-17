//! Pixel-accurate virtualized scroll container state.

use std::ops::Range;

use super::geometry::{Point, Rect};

/// One wheel notch (`WHEEL_DELTA`).
pub const WHEEL_DELTA: f32 = 120.0;
/// Smallest thumb length so it stays grabbable on huge content.
pub const MIN_THUMB: f32 = 20.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScrollState {
    offset: f32,
    content: f32,
    viewport: f32,
    drag: Option<(f32, f32)>,
}

impl ScrollState {
    pub fn new(content: f32, viewport: f32) -> Self {
        let mut s = Self::default();
        s.set_extent(content, viewport);
        s
    }

    pub fn offset(&self) -> f32 {
        self.offset
    }

    pub fn content(&self) -> f32 {
        self.content
    }

    pub fn viewport(&self) -> f32 {
        self.viewport
    }

    pub fn max_offset(&self) -> f32 {
        (self.content - self.viewport).max(0.0)
    }

    pub fn can_scroll(&self) -> bool {
        self.max_offset() > 0.0
    }

    /// Update content/viewport size, re-clamping the offset.
    pub fn set_extent(&mut self, content: f32, viewport: f32) {
        self.content = content.max(0.0);
        self.viewport = viewport.max(0.0);
        self.offset = self.offset.clamp(0.0, self.max_offset());
    }

    /// Set the offset (clamped); returns whether it changed.
    pub fn scroll_to(&mut self, offset: f32) -> bool {
        let next = offset.clamp(0.0, self.max_offset());
        let changed = next != self.offset;
        self.offset = next;
        changed
    }

    pub fn scroll_by(&mut self, delta: f32) -> bool {
        self.scroll_to(self.offset + delta)
    }

    /// Apply a `WM_MOUSEWHEEL` delta (positive = away from user = scroll up).
    pub fn wheel(&mut self, wheel_delta: i32, pixels_per_notch: f32) -> bool {
        self.scroll_by(-(wheel_delta as f32 / WHEEL_DELTA) * pixels_per_notch)
    }

    /// Minimal scroll so `[top, top + height)` is visible.
    pub fn scroll_into_view(&mut self, top: f32, height: f32) -> bool {
        if top < self.offset {
            self.scroll_to(top)
        } else if top + height > self.offset + self.viewport {
            self.scroll_to(top + height - self.viewport)
        } else {
            false
        }
    }

    /// Indices of fixed-height items intersecting the viewport.
    pub fn visible_range(&self, item_height: f32, count: usize) -> Range<usize> {
        if item_height <= 0.0 || count == 0 {
            return 0..0;
        }
        let first = (self.offset / item_height).floor() as usize;
        let last = ((self.offset + self.viewport) / item_height).ceil() as usize;
        first.min(count)..last.min(count)
    }

    /// Thumb rectangle within a vertical `track`; `None` when nothing scrolls.
    pub fn thumb_rect(&self, track: Rect) -> Option<Rect> {
        if !self.can_scroll() || self.content <= 0.0 || track.height <= 0.0 {
            return None;
        }
        let len = (track.height * self.viewport / self.content)
            .max(MIN_THUMB)
            .min(track.height);
        let travel = track.height - len;
        let y = track.y + travel * (self.offset / self.max_offset());
        Some(Rect::new(track.x, y, track.width, len))
    }

    /// Start dragging if `pointer` is on the thumb.
    pub fn begin_thumb_drag(&mut self, pointer: Point, track: Rect) -> bool {
        match self.thumb_rect(track) {
            Some(thumb) if thumb.contains(pointer) => {
                self.drag = Some((pointer.y, self.offset));
                true
            }
            _ => false,
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Move the thumb with the pointer; returns whether the offset changed.
    pub fn drag_thumb(&mut self, pointer: Point, track: Rect) -> bool {
        let (Some((start_y, start_offset)), Some(thumb)) = (self.drag, self.thumb_rect(track))
        else {
            return false;
        };
        let travel = track.height - thumb.height;
        if travel <= 0.0 {
            return false;
        }
        let ratio = self.max_offset() / travel;
        self.scroll_to(start_offset + (pointer.y - start_y) * ratio)
    }

    pub fn end_thumb_drag(&mut self) {
        self.drag = None;
    }
}
