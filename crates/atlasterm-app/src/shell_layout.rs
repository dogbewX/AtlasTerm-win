//! Pure hit-region geometry for the native 3-column shell (no HWND, all values in DIPs).
//!
//! ```text
//! ┌──────────────────────────────── Toolbar (44) ────────────────────────────────┐
//! │ Sidebar (220) │ UpdateBanner (28, optional)                │ Inspector (300) │
//! │  Sections     │ TabBar                                     │  Info|Commands  │
//! │               │ Content (SplitTree / 2 · 2 stacked · 3 · 4)│                 │
//! │  Recent       │ StatusBar                                  │                 │
//! └───────────────┴────────────────────────────────────────────┴─────────────────┘
//! ```

use atlasterm_core::session::split_node::{Axis, SplitNode};
use atlasterm_core::ui_kit::{Point, Rect};

pub const UPDATE_BANNER_HEIGHT: f32 = 28.0;
pub const TOOLBAR_HEIGHT: f32 = 44.0;
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 220.0;
pub const INSPECTOR_DEFAULT_WIDTH: f32 = 300.0;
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

/// Layout-first grid presets offered by the toolbar and `Ctrl+Alt+2/3/4`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GridPreset {
    /// 2 side by side.
    Two,
    /// 2 stacked.
    TwoStacked,
    /// 3 columns.
    Three,
    /// 2 × 2 grid.
    Four,
}

impl GridPreset {
    pub fn slot_count(self) -> usize {
        match self {
            GridPreset::Two | GridPreset::TwoStacked => 2,
            GridPreset::Three => 3,
            GridPreset::Four => 4,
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
    /// Default widths; banner hidden, sidebar and inspector visible.
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            banner_visible: false,
            sidebar_visible: true,
            inspector_visible: true,
            sidebar_width: SIDEBAR_DEFAULT_WIDTH,
            inspector_width: INSPECTOR_DEFAULT_WIDTH,
            recent_height: RECENT_HEIGHT,
        }
    }
}

/// Toolbar controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolbarButton {
    SidebarToggle,
    NewSession,
    /// Shell-profile dropdown next to `+`.
    ShellDropdown,
    Layout(GridPreset),
    Expand,
    /// `● N blocked` capsule.
    BlockedCapsule,
    Settings,
    InspectorToggle,
}

/// What lies under a point (controls and resizer bands before their containers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShellHit {
    Toolbar,
    ToolbarButton(ToolbarButton),
    BannerDownload,
    BannerDismiss,
    Banner,
    Sidebar,
    SidebarResizer,
    /// Bottom `Recent` panel of the sidebar.
    SidebarRecent,
    /// Drag band between sidebar sections and `Recent`.
    RecentResizer,
    TabBar,
    Content,
    Inspector,
    InspectorResizer,
    StatusBar,
}

/// Every top-level region of the main window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShellLayout {
    pub window: Rect,
    pub toolbar: Rect,
    pub sidebar: Option<Rect>,
    pub sidebar_sections: Option<Rect>,
    pub sidebar_recent: Option<Rect>,
    pub recent_resize_handle: Option<Rect>,
    pub sidebar_resize_handle: Option<Rect>,
    /// Whole center column (banner + tab bar + content + status bar).
    pub center: Rect,
    pub banner: Option<Rect>,
    pub banner_download: Option<Rect>,
    pub banner_dismiss: Option<Rect>,
    pub tab_bar: Rect,
    pub content: Rect,
    pub status_bar: Rect,
    pub inspector: Option<Rect>,
    pub inspector_resize_handle: Option<Rect>,
    pub sidebar_toggle: Rect,
    pub new_session: Rect,
    pub shell_dropdown: Rect,
    /// 2, 2 stacked, 3, 4 (left to right).
    pub layout_buttons: [Rect; 4],
    pub expand: Rect,
    pub blocked_capsule: Rect,
    pub settings: Rect,
    pub inspector_toggle: Rect,
}

const LAYOUT_PRESETS: [GridPreset; 4] = [
    GridPreset::Two,
    GridPreset::TwoStacked,
    GridPreset::Three,
    GridPreset::Four,
];

impl ShellLayout {
    pub fn compute(input: &ShellLayoutInput) -> Self {
        let window = Rect::new(0.0, 0.0, input.width.max(0.0), input.height.max(0.0));
        let (toolbar, body) = window.split_top(TOOLBAR_HEIGHT);
        let mut center = body;

        let (sidebar, sidebar_resize_handle) = if input.sidebar_visible {
            let w = clamp_width(input.sidebar_width, SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
            let (s, c) = center.split_left(w);
            center = c;
            (Some(s), Some(vertical_handle(s.right(), s)))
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
            (Some(i), Some(vertical_handle(i.x, i)))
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

        let mut rest = center;
        let (banner, banner_download, banner_dismiss) = if input.banner_visible {
            let (b, r) = rest.split_top(UPDATE_BANNER_HEIGHT);
            rest = r;
            let (b_rest, dismiss) = b.split_right(UPDATE_BANNER_HEIGHT);
            let (_, download) = b_rest.split_right(88.0);
            (
                Some(b),
                Some(download.inset(4.0, 4.0)),
                Some(dismiss.inset(4.0, 4.0)),
            )
        } else {
            (None, None, None)
        };
        let (tab_bar, rest) = rest.split_top(TAB_BAR_HEIGHT);
        let (content, status_bar) = rest.split_bottom(STATUS_BAR_HEIGHT);

        let t = toolbar_layout(toolbar);
        ShellLayout {
            window,
            toolbar,
            sidebar,
            sidebar_sections,
            sidebar_recent,
            recent_resize_handle,
            sidebar_resize_handle,
            center,
            banner,
            banner_download,
            banner_dismiss,
            tab_bar,
            content,
            status_bar,
            inspector,
            inspector_resize_handle,
            sidebar_toggle: t.sidebar_toggle,
            new_session: t.new_session,
            shell_dropdown: t.shell_dropdown,
            layout_buttons: t.layout_buttons,
            expand: t.expand,
            blocked_capsule: t.blocked_capsule,
            settings: t.settings,
            inspector_toggle: t.inspector_toggle,
        }
    }

    /// Innermost region under `p`, or `None` outside the window. Resizer bands win over the
    /// panels they border.
    pub fn hit_test(&self, p: Point) -> Option<ShellHit> {
        if !self.window.contains(p) {
            return None;
        }
        let in_opt = |r: Option<Rect>| r.is_some_and(|r| r.contains(p));
        if self.toolbar.contains(p) {
            let mut controls = vec![
                (self.sidebar_toggle, ToolbarButton::SidebarToggle),
                (self.new_session, ToolbarButton::NewSession),
                (self.shell_dropdown, ToolbarButton::ShellDropdown),
                (self.expand, ToolbarButton::Expand),
                (self.blocked_capsule, ToolbarButton::BlockedCapsule),
                (self.settings, ToolbarButton::Settings),
                (self.inspector_toggle, ToolbarButton::InspectorToggle),
            ];
            for (r, preset) in self.layout_buttons.iter().zip(LAYOUT_PRESETS) {
                controls.push((*r, ToolbarButton::Layout(preset)));
            }
            return Some(
                controls
                    .iter()
                    .find(|(r, _)| r.contains(p))
                    .map(|(_, b)| ShellHit::ToolbarButton(*b))
                    .unwrap_or(ShellHit::Toolbar),
            );
        }
        if in_opt(self.sidebar_resize_handle) {
            return Some(ShellHit::SidebarResizer);
        }
        if in_opt(self.inspector_resize_handle) {
            return Some(ShellHit::InspectorResizer);
        }
        if in_opt(self.recent_resize_handle) {
            return Some(ShellHit::RecentResizer);
        }
        if in_opt(self.sidebar_recent) {
            return Some(ShellHit::SidebarRecent);
        }
        if in_opt(self.sidebar) {
            return Some(ShellHit::Sidebar);
        }
        if in_opt(self.inspector) {
            return Some(ShellHit::Inspector);
        }
        if in_opt(self.banner_download) {
            return Some(ShellHit::BannerDownload);
        }
        if in_opt(self.banner_dismiss) {
            return Some(ShellHit::BannerDismiss);
        }
        if in_opt(self.banner) {
            return Some(ShellHit::Banner);
        }
        if self.tab_bar.contains(p) {
            return Some(ShellHit::TabBar);
        }
        if self.status_bar.contains(p) {
            return Some(ShellHit::StatusBar);
        }
        if self.content.contains(p) {
            return Some(ShellHit::Content);
        }
        None
    }
}

/// Drag band centered on the vertical edge at `x`, spanning `column`'s height.
fn vertical_handle(x: f32, column: Rect) -> Rect {
    Rect::new(
        x - RESIZE_HANDLE_WIDTH / 2.0,
        column.y,
        RESIZE_HANDLE_WIDTH,
        column.height,
    )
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

struct ToolbarRects {
    sidebar_toggle: Rect,
    new_session: Rect,
    shell_dropdown: Rect,
    layout_buttons: [Rect; 4],
    expand: Rect,
    blocked_capsule: Rect,
    settings: Rect,
    inspector_toggle: Rect,
}

fn toolbar_layout(toolbar: Rect) -> ToolbarRects {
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
    let layout_buttons =
        std::array::from_fn(|i| button(x + i as f32 * LAYOUT_BUTTON_WIDTH, LAYOUT_BUTTON_WIDTH));
    x += 4.0 * LAYOUT_BUTTON_WIDTH + TOOLBAR_SPACING * 2.0;
    let expand = button(x, TOOLBAR_BUTTON);

    // Right cluster (right to left): Inspector toggle, Settings, blocked capsule.
    let mut rx = toolbar.right() - TOOLBAR_PAD - TOOLBAR_BUTTON;
    let inspector_toggle = button(rx, TOOLBAR_BUTTON);
    rx -= TOOLBAR_SPACING + TOOLBAR_BUTTON;
    let settings = button(rx, TOOLBAR_BUTTON);
    rx -= TOOLBAR_SPACING * 2.0 + BLOCKED_CAPSULE_WIDTH;
    let blocked_capsule = Rect::new(rx, y + 2.0, BLOCKED_CAPSULE_WIDTH, TOOLBAR_BUTTON - 4.0);

    ToolbarRects {
        sidebar_toggle,
        new_session,
        shell_dropdown,
        layout_buttons,
        expand,
        blocked_capsule,
        settings,
        inspector_toggle,
    }
}

/// Slot rects for a layout-first grid inside `content`, row-major (Four: TL, TR, BL, BR),
/// separated by [`GRID_GAP`].
pub fn grid_slot_rects(content: Rect, preset: GridPreset) -> Vec<Rect> {
    match preset {
        GridPreset::Two => content.columns(2, GRID_GAP),
        GridPreset::TwoStacked => content.rows(2, GRID_GAP),
        GridPreset::Three => content.columns(3, GRID_GAP),
        GridPreset::Four => content
            .rows(2, GRID_GAP)
            .into_iter()
            .flat_map(|row| row.columns(2, GRID_GAP))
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
        assert_eq!(l.toolbar.height, TOOLBAR_HEIGHT);
        assert_eq!(l.banner.unwrap().height, UPDATE_BANNER_HEIGHT);
        assert_eq!(l.banner.unwrap().y, TOOLBAR_HEIGHT);
        assert_eq!(l.sidebar.unwrap().width, SIDEBAR_DEFAULT_WIDTH);
        assert_eq!(l.inspector.unwrap().width, INSPECTOR_DEFAULT_WIDTH);
        assert_eq!(
            l.center.width,
            1400.0 - SIDEBAR_DEFAULT_WIDTH - INSPECTOR_DEFAULT_WIDTH
        );
    }

    #[test]
    fn four_grid_is_two_by_two() {
        let r = grid_slot_rects(Rect::new(0.0, 0.0, 204.0, 104.0), GridPreset::Four);
        assert_eq!(r.len(), 4);
        assert_eq!(r[3], Rect::new(104.0, 54.0, 100.0, 50.0));
    }
}
