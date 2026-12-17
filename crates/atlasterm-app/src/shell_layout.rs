//! Pure hit-region geometry for the native 3-column shell (no HWND, all values in DIPs).
//!
//! ```text
//! ┌──────────────────────── UpdateBanner (28, optional) ─────────────────────────┐
//! ├──────────────────────────────── Toolbar (44) ────────────────────────────────┤
//! │ Sidebar (220) │ TabBar                                     │ Inspector (300) │
//! │  Sections     │ Content (SplitTree / 2 · 2 stacked · 3 · 4)│  Info|Commands  │
//! │  Recent       │                                            │                 │
//! ├───────────────────────────────── StatusBar ──────────────────────────────────┤
//! ```

use atlasterm_core::session::split_node::{Axis, SplitNode};
use atlasterm_core::ui_kit::{Point, Rect};

pub const BANNER_HEIGHT: f32 = 28.0;
pub const TOOLBAR_HEIGHT: f32 = 44.0;
pub const SIDEBAR_WIDTH: f32 = 220.0;
pub const INSPECTOR_WIDTH: f32 = 300.0;
pub const TAB_BAR_HEIGHT: f32 = 32.0;
pub const STATUS_BAR_HEIGHT: f32 = 24.0;
pub const RECENT_HEIGHT: f32 = 160.0;
pub const PANE_HEADER_HEIGHT: f32 = 24.0;

pub const SIDEBAR_MIN_WIDTH: f32 = 160.0;
pub const SIDEBAR_MAX_WIDTH: f32 = 480.0;
pub const INSPECTOR_MIN_WIDTH: f32 = 220.0;
pub const INSPECTOR_MAX_WIDTH: f32 = 600.0;
pub const RECENT_MIN_HEIGHT: f32 = 60.0;
/// Width of the invisible drag strip on a column edge.
pub const RESIZE_HANDLE_WIDTH: f32 = 6.0;
/// Gap between layout-first grid slots and split children.
pub const GRID_GAP: f32 = 4.0;

const TOOLBAR_BUTTON: f32 = 28.0;
const TOOLBAR_PAD: f32 = 8.0;
const TOOLBAR_SPACING: f32 = 4.0;
const LAYOUT_BUTTON_WIDTH: f32 = 56.0;
const BLOCKED_CAPSULE_WIDTH: f32 = 96.0;

pub const TOAST_WIDTH: f32 = 320.0;
pub const TOAST_HEIGHT: f32 = 64.0;
pub const TOAST_MARGIN: f32 = 12.0;
pub const TOAST_SPACING: f32 = 8.0;

/// Layout-first grid shapes offered by the toolbar and `Ctrl+Alt+2/3/4`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GridShape {
    /// 2 side by side.
    Two,
    /// 2 stacked.
    TwoStacked,
    /// 3 columns.
    Three,
    /// 2 × 2 grid.
    Four,
}

impl GridShape {
    pub fn slot_count(self) -> usize {
        match self {
            GridShape::Two | GridShape::TwoStacked => 2,
            GridShape::Three => 3,
            GridShape::Four => 4,
        }
    }
}

/// Inputs that drive the outer frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShellLayoutInput {
    pub width: f32,
    pub height: f32,
    pub banner_visible: bool,
    pub sidebar_visible: bool,
    pub inspector_visible: bool,
    pub sidebar_width: f32,
    pub inspector_width: f32,
    pub recent_height: f32,
}

impl ShellLayoutInput {
    /// Default widths with everything except the banner visible.
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            banner_visible: false,
            sidebar_visible: true,
            inspector_visible: true,
            sidebar_width: SIDEBAR_WIDTH,
            inspector_width: INSPECTOR_WIDTH,
            recent_height: RECENT_HEIGHT,
        }
    }
}

/// Toolbar control rects (left cluster then right cluster).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ToolbarLayout {
    pub sidebar_toggle: Rect,
    pub new_session: Rect,
    pub shell_dropdown: Rect,
    pub layout_two: Rect,
    pub layout_two_stacked: Rect,
    pub layout_three: Rect,
    pub layout_four: Rect,
    pub expand: Rect,
    pub blocked_capsule: Rect,
    pub settings: Rect,
    pub inspector_toggle: Rect,
}

/// Every top-level region of the main window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShellLayout {
    pub window: Rect,
    pub banner: Option<Rect>,
    pub banner_download: Option<Rect>,
    pub banner_dismiss: Option<Rect>,
    pub toolbar: Rect,
    pub toolbar_controls: ToolbarLayout,
    pub sidebar: Option<Rect>,
    pub sidebar_sections: Option<Rect>,
    pub sidebar_recent: Option<Rect>,
    pub recent_resize_handle: Option<Rect>,
    pub sidebar_resize_handle: Option<Rect>,
    pub center: Rect,
    pub tab_bar: Rect,
    pub content: Rect,
    pub inspector: Option<Rect>,
    pub inspector_resize_handle: Option<Rect>,
    pub status_bar: Rect,
}

/// What lies under a point, in priority order (controls before their containers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShellHit {
    BannerDownload,
    BannerDismiss,
    Banner,
    SidebarToggle,
    NewSession,
    ShellDropdown,
    Layout(GridShape),
    Expand,
    BlockedCapsule,
    Settings,
    InspectorToggle,
    Toolbar,
    SidebarResize,
    InspectorResize,
    RecentResize,
    SidebarSections,
    SidebarRecent,
    TabBar,
    Content,
    Inspector,
    StatusBar,
}

impl ShellLayout {
    pub fn compute(input: &ShellLayoutInput) -> Self {
        let window = Rect::new(0.0, 0.0, input.width.max(0.0), input.height.max(0.0));
        let mut rest = window;

        let (banner, banner_download, banner_dismiss) = if input.banner_visible {
            let (b, r) = rest.split_top(BANNER_HEIGHT);
            rest = r;
            let (b_rest, dismiss) = b.split_right(BANNER_HEIGHT);
            let (_, download) = b_rest.split_right(88.0);
            (
                Some(b),
                Some(download.inset(4.0, 4.0)),
                Some(dismiss.inset(4.0, 4.0)),
            )
        } else {
            (None, None, None)
        };

        let (toolbar, r) = rest.split_top(TOOLBAR_HEIGHT);
        rest = r;
        let (body, status_bar) = rest.split_bottom(STATUS_BAR_HEIGHT);
        let mut center = body;

        let (sidebar, sidebar_resize_handle) = if input.sidebar_visible {
            let w = clamp_width(input.sidebar_width, SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
            let (s, c) = center.split_left(w);
            center = c;
            let handle = Rect::new(
                s.right() - RESIZE_HANDLE_WIDTH / 2.0,
                s.y,
                RESIZE_HANDLE_WIDTH,
                s.height,
            );
            (Some(s), Some(handle))
        } else {
            (None, None)
        };

        let (inspector, inspector_resize_handle) = if input.inspector_visible {
            let w = clamp_width(
                input.inspector_width,
                INSPECTOR_MIN_WIDTH,
                INSPECTOR_MAX_WIDTH,
            );
            let (c, i) = center.split_right(w);
            center = c;
            let handle = Rect::new(
                i.x - RESIZE_HANDLE_WIDTH / 2.0,
                i.y,
                RESIZE_HANDLE_WIDTH,
                i.height,
            );
            (Some(i), Some(handle))
        } else {
            (None, None)
        };

        let (sidebar_sections, sidebar_recent, recent_resize_handle) = match sidebar {
            Some(s) => {
                let max = (s.height - RECENT_MIN_HEIGHT).max(RECENT_MIN_HEIGHT);
                let h = input.recent_height.clamp(RECENT_MIN_HEIGHT, max);
                let (sections, recent) = s.split_bottom(h);
                let handle = Rect::new(
                    recent.x,
                    recent.y - RESIZE_HANDLE_WIDTH / 2.0,
                    recent.width,
                    RESIZE_HANDLE_WIDTH,
                );
                (Some(sections), Some(recent), Some(handle))
            }
            None => (None, None, None),
        };

        let (tab_bar, content) = center.split_top(TAB_BAR_HEIGHT);

        ShellLayout {
            window,
            banner,
            banner_download,
            banner_dismiss,
            toolbar,
            toolbar_controls: toolbar_layout(toolbar),
            sidebar,
            sidebar_sections,
            sidebar_recent,
            recent_resize_handle,
            sidebar_resize_handle,
            center,
            tab_bar,
            content,
            inspector,
            inspector_resize_handle,
            status_bar,
        }
    }

    /// Topmost region under `p`, or `None` outside the window.
    pub fn hit_test(&self, p: Point) -> Option<ShellHit> {
        if !self.window.contains(p) {
            return None;
        }
        let in_opt = |r: Option<Rect>| r.is_some_and(|r| r.contains(p));
        if in_opt(self.banner_download) {
            return Some(ShellHit::BannerDownload);
        }
        if in_opt(self.banner_dismiss) {
            return Some(ShellHit::BannerDismiss);
        }
        if in_opt(self.banner) {
            return Some(ShellHit::Banner);
        }
        if self.toolbar.contains(p) {
            let t = &self.toolbar_controls;
            let controls = [
                (t.sidebar_toggle, ShellHit::SidebarToggle),
                (t.new_session, ShellHit::NewSession),
                (t.shell_dropdown, ShellHit::ShellDropdown),
                (t.layout_two, ShellHit::Layout(GridShape::Two)),
                (
                    t.layout_two_stacked,
                    ShellHit::Layout(GridShape::TwoStacked),
                ),
                (t.layout_three, ShellHit::Layout(GridShape::Three)),
                (t.layout_four, ShellHit::Layout(GridShape::Four)),
                (t.expand, ShellHit::Expand),
                (t.blocked_capsule, ShellHit::BlockedCapsule),
                (t.settings, ShellHit::Settings),
                (t.inspector_toggle, ShellHit::InspectorToggle),
            ];
            return Some(
                controls
                    .iter()
                    .find(|(r, _)| r.contains(p))
                    .map(|(_, h)| *h)
                    .unwrap_or(ShellHit::Toolbar),
            );
        }
        if self.status_bar.contains(p) {
            return Some(ShellHit::StatusBar);
        }
        if in_opt(self.sidebar_resize_handle) {
            return Some(ShellHit::SidebarResize);
        }
        if in_opt(self.inspector_resize_handle) {
            return Some(ShellHit::InspectorResize);
        }
        if in_opt(self.recent_resize_handle) {
            return Some(ShellHit::RecentResize);
        }
        if in_opt(self.sidebar_recent) {
            return Some(ShellHit::SidebarRecent);
        }
        if in_opt(self.sidebar_sections) {
            return Some(ShellHit::SidebarSections);
        }
        if in_opt(self.inspector) {
            return Some(ShellHit::Inspector);
        }
        if self.tab_bar.contains(p) {
            return Some(ShellHit::TabBar);
        }
        if self.content.contains(p) {
            return Some(ShellHit::Content);
        }
        None
    }
}

fn clamp_width(w: f32, min: f32, max: f32) -> f32 {
    if w.is_finite() {
        w.clamp(min, max)
    } else {
        min
    }
}

/// Sidebar width after dragging its handle to `pointer_x` (window coordinates).
pub fn sidebar_width_for_drag(pointer_x: f32) -> f32 {
    clamp_width(pointer_x, SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
}

/// Inspector width after dragging its handle to `pointer_x` in a window `window_width` wide.
pub fn inspector_width_for_drag(window_width: f32, pointer_x: f32) -> f32 {
    clamp_width(
        window_width - pointer_x,
        INSPECTOR_MIN_WIDTH,
        INSPECTOR_MAX_WIDTH,
    )
}

fn toolbar_layout(toolbar: Rect) -> ToolbarLayout {
    let y = toolbar.y + (toolbar.height - TOOLBAR_BUTTON) / 2.0;
    let button = |x: f32, w: f32| Rect::new(x, y, w, TOOLBAR_BUTTON);

    // Left cluster: sidebar toggle, `+` and its shell-profile dropdown, layout group, Expand.
    let mut x = toolbar.x + TOOLBAR_PAD;
    let sidebar_toggle = button(x, TOOLBAR_BUTTON);
    x += TOOLBAR_BUTTON + TOOLBAR_SPACING * 2.0;
    let new_session = button(x, TOOLBAR_BUTTON);
    x += TOOLBAR_BUTTON;
    let shell_dropdown = button(x, 16.0);
    x += 16.0 + TOOLBAR_SPACING * 3.0;
    let layout = |x: &mut f32| {
        let r = button(*x, LAYOUT_BUTTON_WIDTH);
        *x += LAYOUT_BUTTON_WIDTH;
        r
    };
    let layout_two = layout(&mut x);
    let layout_two_stacked = layout(&mut x);
    let layout_three = layout(&mut x);
    let layout_four = layout(&mut x);
    x += TOOLBAR_SPACING * 2.0;
    let expand = button(x, TOOLBAR_BUTTON);

    // Right cluster (right to left): Inspector toggle, Settings, blocked capsule.
    let mut rx = toolbar.right() - TOOLBAR_PAD - TOOLBAR_BUTTON;
    let inspector_toggle = button(rx, TOOLBAR_BUTTON);
    rx -= TOOLBAR_SPACING + TOOLBAR_BUTTON;
    let settings = button(rx, TOOLBAR_BUTTON);
    rx -= TOOLBAR_SPACING * 2.0 + BLOCKED_CAPSULE_WIDTH;
    let blocked_capsule = Rect::new(rx, y + 2.0, BLOCKED_CAPSULE_WIDTH, TOOLBAR_BUTTON - 4.0);

    ToolbarLayout {
        sidebar_toggle,
        new_session,
        shell_dropdown,
        layout_two,
        layout_two_stacked,
        layout_three,
        layout_four,
        expand,
        blocked_capsule,
        settings,
        inspector_toggle,
    }
}

/// Slot rects for a layout-first grid, in slot order (reading order).
pub fn grid_slot_rects(content: Rect, shape: GridShape, gap: f32) -> Vec<Rect> {
    match shape {
        GridShape::Two => content.columns(2, gap),
        GridShape::TwoStacked => content.rows(2, gap),
        GridShape::Three => content.columns(3, gap),
        GridShape::Four => content
            .rows(2, gap)
            .into_iter()
            .flat_map(|row| row.columns(2, gap))
            .collect(),
    }
}

/// Pane header and terminal body inside one pane / slot rect.
pub fn pane_header_split(slot: Rect) -> (Rect, Rect) {
    slot.split_top(PANE_HEADER_HEIGHT)
}

/// A laid-out leaf of a split tree.
#[derive(Debug, Clone, PartialEq)]
pub struct LeafRect {
    /// Pane id, or empty-slot id.
    pub id: String,
    pub is_empty: bool,
    pub rect: Rect,
}

/// A draggable divider between two split children.
#[derive(Debug, Clone, PartialEq)]
pub struct DividerRect {
    pub split_id: String,
    pub axis: Axis,
    /// The full rect of the parent split (for ratio-from-pointer conversion).
    pub parent: Rect,
    pub rect: Rect,
}

/// Lays out a recursive split tree into leaf and divider rects.
pub fn layout_split_tree(
    node: &SplitNode,
    rect: Rect,
    gap: f32,
) -> (Vec<LeafRect>, Vec<DividerRect>) {
    let mut leaves = Vec::new();
    let mut dividers = Vec::new();
    walk_split(node, rect, gap, &mut leaves, &mut dividers);
    (leaves, dividers)
}

fn walk_split(
    node: &SplitNode,
    rect: Rect,
    gap: f32,
    leaves: &mut Vec<LeafRect>,
    dividers: &mut Vec<DividerRect>,
) {
    match node {
        SplitNode::Pane { pane } => leaves.push(LeafRect {
            id: pane.id.clone(),
            is_empty: false,
            rect,
        }),
        SplitNode::Empty { id } => leaves.push(LeafRect {
            id: id.clone(),
            is_empty: true,
            rect,
        }),
        SplitNode::Split {
            id,
            axis,
            ratio,
            first,
            second,
        } => {
            let ratio = (*ratio as f32).clamp(0.0, 1.0);
            let (a, divider, b) = match axis {
                Axis::Horizontal => {
                    let avail = (rect.width - gap).max(0.0);
                    let w = avail * ratio;
                    (
                        Rect::new(rect.x, rect.y, w, rect.height),
                        Rect::new(rect.x + w, rect.y, gap, rect.height),
                        Rect::new(rect.x + w + gap, rect.y, avail - w, rect.height),
                    )
                }
                Axis::Vertical => {
                    let avail = (rect.height - gap).max(0.0);
                    let h = avail * ratio;
                    (
                        Rect::new(rect.x, rect.y, rect.width, h),
                        Rect::new(rect.x, rect.y + h, rect.width, gap),
                        Rect::new(rect.x, rect.y + h + gap, rect.width, avail - h),
                    )
                }
            };
            dividers.push(DividerRect {
                split_id: id.clone(),
                axis: *axis,
                parent: rect,
                rect: divider,
            });
            walk_split(first, a, gap, leaves, dividers);
            walk_split(second, b, gap, leaves, dividers);
        }
    }
}

/// Split ratio for a divider dragged to `pointer` inside `parent`.
pub fn ratio_for_drag(parent: Rect, axis: Axis, pointer: Point) -> f64 {
    let r = match axis {
        Axis::Horizontal if parent.width > 0.0 => (pointer.x - parent.x) / parent.width,
        Axis::Vertical if parent.height > 0.0 => (pointer.y - parent.y) / parent.height,
        _ => 0.5,
    };
    (r as f64).clamp(
        atlasterm_core::session::split_node::MIN_SPLIT_RATIO,
        atlasterm_core::session::split_node::MAX_SPLIT_RATIO,
    )
}

/// Bottom-right toast rects (index 0 is the newest, closest to the corner).
pub fn toast_rects(content: Rect, count: usize) -> Vec<Rect> {
    (0..count)
        .map(|i| {
            let x = content.right() - TOAST_MARGIN - TOAST_WIDTH;
            let y = content.bottom()
                - TOAST_MARGIN
                - TOAST_HEIGHT
                - i as f32 * (TOAST_HEIGHT + TOAST_SPACING);
            Rect::new(x, y, TOAST_WIDTH, TOAST_HEIGHT)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_frame_dimensions() {
        let mut input = ShellLayoutInput::new(1400.0, 900.0);
        input.banner_visible = true;
        let l = ShellLayout::compute(&input);
        assert_eq!(l.banner.unwrap().height, BANNER_HEIGHT);
        assert_eq!(l.toolbar.y, BANNER_HEIGHT);
        assert_eq!(l.toolbar.height, TOOLBAR_HEIGHT);
        assert_eq!(l.sidebar.unwrap().width, SIDEBAR_WIDTH);
        assert_eq!(l.inspector.unwrap().width, INSPECTOR_WIDTH);
        assert_eq!(l.center.width, 1400.0 - SIDEBAR_WIDTH - INSPECTOR_WIDTH);
    }

    #[test]
    fn four_grid_is_two_by_two() {
        let r = grid_slot_rects(Rect::new(0.0, 0.0, 204.0, 104.0), GridShape::Four, 4.0);
        assert_eq!(r.len(), 4);
        assert_eq!(r[3], Rect::new(104.0, 54.0, 100.0, 50.0));
    }
}
