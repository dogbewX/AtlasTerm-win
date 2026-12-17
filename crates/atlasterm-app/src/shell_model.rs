//! Pure view-model state for the native shell: column visibility and widths, update banner,
//! inspector tab, layout selection, the 3-second press-and-hold sidebar rename and the in-app
//! `ToastStack`. Time is always injected as milliseconds so tests use a fake clock.

use atlasterm_core::ui_kit::{HoldStatus, HoldTracker, Point};

use crate::keymap::ShellCommand;
use crate::shell_layout::{
    inspector_width_for_drag, sidebar_width_for_drag, GridShape, ShellLayoutInput, INSPECTOR_WIDTH,
    RECENT_HEIGHT, SIDEBAR_WIDTH,
};

/// Inspector segmented tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InspectorTab {
    #[default]
    Info,
    Commands,
}

/// Phase of the sidebar press-and-hold rename.
#[derive(Debug, Clone, PartialEq)]
pub enum RenamePhase {
    Idle,
    /// Pointer held on `target`; `progress` in `[0, 1]` drives the tint fill.
    Holding {
        target: String,
        progress: f32,
    },
    /// Inline rename editor open on `target`.
    Editing {
        target: String,
    },
}

/// 3-second press-and-hold inline rename for sidebar section rows.
///
/// Releasing before 3 s cancels; holding 3 s or more enters rename (either on the next
/// [`tick`](Self::tick) while still held or on release). Double-clicks never rename.
#[derive(Debug, Clone, Default)]
pub struct HoldRename {
    tracker: HoldTracker,
    target: Option<String>,
    editing: Option<String>,
}

impl HoldRename {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pointer pressed on `target`. A double-click press cancels any pending hold instead.
    pub fn press(&mut self, target: &str, pos: Point, now_ms: u64, double_click: bool) {
        if double_click {
            self.cancel_hold();
            return;
        }
        self.target = Some(target.to_string());
        self.tracker.press(pos, now_ms);
    }

    /// Pointer moved; moving more than 4 px cancels the hold.
    pub fn pointer_move(&mut self, pos: Point) {
        if self.tracker.pointer_move(pos) {
            self.target = None;
        }
    }

    /// Advances the hold; enters rename once 3 s have elapsed.
    pub fn tick(&mut self, now_ms: u64) -> RenamePhase {
        if self.target.is_some() && self.tracker.poll(now_ms) == HoldStatus::Completed {
            self.enter_editing();
        }
        self.phase(now_ms)
    }

    /// Pointer released; completes the rename when held for 3 s or more, else cancels.
    pub fn release(&mut self, now_ms: u64) -> RenamePhase {
        if self.target.is_some() && self.tracker.is_complete(now_ms) {
            self.enter_editing();
        } else {
            self.cancel_hold();
        }
        self.phase(now_ms)
    }

    /// Milliseconds until the hold completes (for a one-shot timer).
    pub fn remaining_ms(&self, now_ms: u64) -> Option<u64> {
        self.target
            .as_ref()
            .and_then(|_| self.tracker.remaining_ms(now_ms))
    }

    pub fn phase(&self, now_ms: u64) -> RenamePhase {
        if let Some(target) = &self.editing {
            return RenamePhase::Editing {
                target: target.clone(),
            };
        }
        match &self.target {
            Some(target) if self.tracker.is_active() => RenamePhase::Holding {
                target: target.clone(),
                progress: self.tracker.progress(now_ms),
            },
            _ => RenamePhase::Idle,
        }
    }

    pub fn editing(&self) -> Option<&str> {
        self.editing.as_deref()
    }

    /// Starts rename directly (context menu, Enter, name-on-create).
    pub fn begin_editing(&mut self, target: &str) {
        self.cancel_hold();
        self.editing = Some(target.to_string());
    }

    /// Ends the inline editor (commit or Escape); returns the target that was being renamed.
    pub fn finish_editing(&mut self) -> Option<String> {
        self.editing.take()
    }

    fn enter_editing(&mut self) {
        self.editing = self.target.take();
        self.tracker.cancel();
    }

    fn cancel_hold(&mut self) {
        self.target = None;
        self.tracker.cancel();
    }
}

pub const MAX_TOASTS: usize = 3;
pub const TOAST_LIFETIME_MS: u64 = 5_000;

/// One in-app toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub title: String,
    pub body: String,
    /// Pane focused when the toast is clicked.
    pub pane_id: Option<String>,
    pub shown_at_ms: u64,
}

/// Bottom-right toast stack: at most 3 visible (newest first), each auto-dismissed after 5 s.
#[derive(Debug, Clone, Default)]
pub struct ToastStack {
    toasts: Vec<Toast>,
    next_id: u64,
}

impl ToastStack {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pushes a toast, dropping the oldest beyond [`MAX_TOASTS`]. Returns its id.
    pub fn push(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        pane_id: Option<String>,
        now_ms: u64,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.toasts.insert(
            0,
            Toast {
                id,
                title: title.into(),
                body: body.into(),
                pane_id,
                shown_at_ms: now_ms,
            },
        );
        self.toasts.truncate(MAX_TOASTS);
        id
    }

    /// Drops expired toasts; returns whether anything changed.
    pub fn expire(&mut self, now_ms: u64) -> bool {
        let before = self.toasts.len();
        self.toasts
            .retain(|t| now_ms.saturating_sub(t.shown_at_ms) < TOAST_LIFETIME_MS);
        before != self.toasts.len()
    }

    /// Clicking a toast dismisses it and returns the pane to focus.
    pub fn click(&mut self, id: u64) -> Option<String> {
        let idx = self.toasts.iter().position(|t| t.id == id)?;
        self.toasts.remove(idx).pane_id
    }

    pub fn dismiss(&mut self, id: u64) {
        self.toasts.retain(|t| t.id != id);
    }

    /// Visible toasts, newest first.
    pub fn toasts(&self) -> &[Toast] {
        &self.toasts
    }

    /// Milliseconds until the next toast expires (for a one-shot timer).
    pub fn next_expiry_ms(&self, now_ms: u64) -> Option<u64> {
        self.toasts
            .iter()
            .map(|t| (t.shown_at_ms + TOAST_LIFETIME_MS).saturating_sub(now_ms))
            .min()
    }
}

/// Number of ended resumable sessions shown in the sidebar `Recent` panel.
pub const RECENT_LIMIT: usize = 5;

/// Shell chrome state that is not part of the persisted `Session`.
#[derive(Debug, Clone)]
pub struct ShellModel {
    pub sidebar_visible: bool,
    pub inspector_visible: bool,
    pub sidebar_width: f32,
    pub inspector_width: f32,
    pub recent_height: f32,
    pub inspector_tab: InspectorTab,
    /// Version offered by `UpdateService`, if any.
    pub update_version: Option<String>,
    /// `×` on the banner hides it for the rest of the session.
    pub banner_dismissed: bool,
    pub blocked_count: usize,
    pub rename: HoldRename,
    pub toasts: ToastStack,
}

impl Default for ShellModel {
    fn default() -> Self {
        Self {
            sidebar_visible: true,
            inspector_visible: true,
            sidebar_width: SIDEBAR_WIDTH,
            inspector_width: INSPECTOR_WIDTH,
            recent_height: RECENT_HEIGHT,
            inspector_tab: InspectorTab::Info,
            update_version: None,
            banner_dismissed: false,
            blocked_count: 0,
            rename: HoldRename::new(),
            toasts: ToastStack::new(),
        }
    }
}

/// What the window must do after the model handled a shell command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellEffect {
    /// Purely visual; repaint.
    Repaint,
    /// Apply a layout-first grid to the active tab.
    ApplyGrid(GridShape),
    /// Needs session / host work outside the view-model.
    Dispatch(ShellCommand),
}

impl ShellModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn banner_visible(&self) -> bool {
        self.update_version.is_some() && !self.banner_dismissed
    }

    pub fn set_update_available(&mut self, version: Option<String>) {
        self.update_version = version;
    }

    pub fn dismiss_banner(&mut self) {
        self.banner_dismissed = true;
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_visible = !self.sidebar_visible;
    }

    pub fn toggle_inspector(&mut self) {
        self.inspector_visible = !self.inspector_visible;
    }

    /// `Ctrl+Alt+C`: reveal the inspector on its `Commands` tab.
    pub fn show_commands(&mut self) {
        self.inspector_visible = true;
        self.inspector_tab = InspectorTab::Commands;
    }

    pub fn drag_sidebar_to(&mut self, pointer_x: f32) {
        self.sidebar_width = sidebar_width_for_drag(pointer_x);
    }

    pub fn drag_inspector_to(&mut self, window_width: f32, pointer_x: f32) {
        self.inspector_width = inspector_width_for_drag(window_width, pointer_x);
    }

    /// Label for the toolbar capsule (`None` hides it).
    pub fn blocked_label(&self) -> Option<String> {
        (self.blocked_count > 0).then(|| format!("\u{25CF} {} blocked", self.blocked_count))
    }

    pub fn layout_input(&self, width: f32, height: f32) -> ShellLayoutInput {
        ShellLayoutInput {
            width,
            height,
            banner_visible: self.banner_visible(),
            sidebar_visible: self.sidebar_visible,
            inspector_visible: self.inspector_visible,
            sidebar_width: self.sidebar_width,
            inspector_width: self.inspector_width,
            recent_height: self.recent_height,
        }
    }

    /// Applies the chrome part of a routed shortcut and reports what is left to do.
    pub fn apply(&mut self, cmd: ShellCommand) -> ShellEffect {
        match cmd {
            ShellCommand::ToggleSidebar => {
                self.toggle_sidebar();
                ShellEffect::Repaint
            }
            ShellCommand::ToggleInspector => {
                self.toggle_inspector();
                ShellEffect::Repaint
            }
            ShellCommand::ShowCommands => {
                self.show_commands();
                ShellEffect::Repaint
            }
            ShellCommand::LayoutSideBySide => ShellEffect::ApplyGrid(GridShape::Two),
            ShellCommand::LayoutStacked => ShellEffect::ApplyGrid(GridShape::TwoStacked),
            ShellCommand::LayoutThreeColumns => ShellEffect::ApplyGrid(GridShape::Three),
            ShellCommand::LayoutFourGrid => ShellEffect::ApplyGrid(GridShape::Four),
            other => ShellEffect::Dispatch(other),
        }
    }
}

/// Status-bar text for a pane header: `⊞ <title> · slot n/N`.
pub fn slot_header_label(title: &str, slot: usize, total: usize) -> String {
    format!("\u{229E} {title} \u{00B7} slot {}/{}", slot + 1, total)
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Point = Point::new(10.0, 10.0);

    #[test]
    fn hold_rename_requires_three_seconds() {
        let mut r = HoldRename::new();
        r.press("s1", P, 1_000, false);
        assert_eq!(r.release(3_999), RenamePhase::Idle);

        r.press("s1", P, 10_000, false);
        assert_eq!(
            r.tick(13_000),
            RenamePhase::Editing {
                target: "s1".into()
            }
        );
    }

    #[test]
    fn double_click_never_renames() {
        let mut r = HoldRename::new();
        r.press("s1", P, 0, false);
        r.release(100);
        r.press("s1", P, 200, true);
        assert_eq!(r.tick(10_000), RenamePhase::Idle);
        assert_eq!(r.release(10_000), RenamePhase::Idle);
    }

    #[test]
    fn toasts_cap_and_expire() {
        let mut s = ToastStack::new();
        for i in 0..4 {
            s.push("t", "b", Some(format!("p{i}")), i * 1_000);
        }
        assert_eq!(s.toasts().len(), MAX_TOASTS);
        assert!(s.expire(6_500));
        assert_eq!(s.toasts().len(), 2);
    }
}
