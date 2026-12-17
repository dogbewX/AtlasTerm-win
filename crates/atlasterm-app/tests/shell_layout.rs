//! Acceptance tests for the native shell's pure layout and view-model logic (spec 09 §3.2-§3.6,
//! job 052 criterion 2): hit-region geometry for the 3-column shell, grid slot rects for the
//! 2 / 2-stacked / 3 / 4 layout-first grids, and the sidebar 3-second press-and-hold rename state
//! machine driven by a fake clock. Everything is headless (no HWND). Tests live in a
//! `shell_layout` module so `cargo test -p atlasterm-app shell` selects them.
//!
//! Geometry is in DIPs using `atlasterm_core::ui_kit::{Rect, Point}`. Column model (matches the
//! macOS reference `ContentView`): the 44pt toolbar spans the full window width; below it the
//! sidebar (left), center column and inspector (right) sit side by side; the 28pt update banner,
//! when shown, sits at the top of the center column above the tab bar.
//!
//! Contract assumed by these tests:
//!
//! ```ignore
//! // crates/atlasterm-app/src/shell_layout.rs  (atlasterm_app_lib::shell_layout)
//! use atlasterm_core::ui_kit::{Point, Rect};
//!
//! pub const UPDATE_BANNER_HEIGHT: f32 = 28.0;
//! pub const TOOLBAR_HEIGHT: f32 = 44.0;
//! pub const SIDEBAR_DEFAULT_WIDTH: f32 = 220.0;
//! pub const INSPECTOR_DEFAULT_WIDTH: f32 = 300.0;
//! pub const TAB_BAR_HEIGHT: f32;      // implementation-defined, > 0
//! pub const STATUS_BAR_HEIGHT: f32;   // implementation-defined, > 0
//!
//! #[derive(Debug, Clone, Copy, PartialEq)]
//! pub struct ShellLayoutInput {
//!     pub width: f32,
//!     pub height: f32,
//!     pub banner_visible: bool,
//!     pub sidebar_visible: bool,
//!     pub inspector_visible: bool,
//!     pub sidebar_width: f32,
//!     pub inspector_width: f32,
//! }
//! impl ShellLayoutInput {
//!     /// Defaults: banner hidden, sidebar + inspector visible at 220 / 300.
//!     pub fn new(width: f32, height: f32) -> Self;
//! }
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum GridPreset { Two, TwoStacked, Three, Four }
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum ToolbarButton { SidebarToggle, NewSession, Layout(GridPreset), Expand, Settings, InspectorToggle }
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum ShellHit {
//!     Toolbar,                      // toolbar background
//!     ToolbarButton(ToolbarButton),
//!     Banner,
//!     Sidebar,
//!     SidebarResizer,               // drag band on the sidebar/center edge
//!     TabBar,
//!     Content,                      // split tree / grid area
//!     Inspector,
//!     InspectorResizer,             // drag band on the center/inspector edge
//!     StatusBar,
//! }
//!
//! #[derive(Debug, Clone, PartialEq)]
//! pub struct ShellLayout {
//!     pub toolbar: Rect,
//!     pub sidebar: Option<Rect>,     // None when hidden
//!     pub center: Rect,              // whole center column (banner + tab bar + content + status bar)
//!     pub banner: Option<Rect>,      // None when hidden
//!     pub tab_bar: Rect,
//!     pub content: Rect,
//!     pub status_bar: Rect,
//!     pub inspector: Option<Rect>,   // None when hidden
//!     pub sidebar_toggle: Rect,      // toolbar buttons
//!     pub new_session: Rect,
//!     pub layout_buttons: [Rect; 4], // 2, 2 stacked, 3, 4 (left to right)
//!     pub expand: Rect,
//!     pub settings: Rect,
//!     pub inspector_toggle: Rect,
//! }
//! impl ShellLayout {
//!     pub fn compute(input: &ShellLayoutInput) -> Self;
//!     /// Innermost region under `p`; resizer bands win over the panels they border.
//!     pub fn hit_test(&self, p: Point) -> Option<ShellHit>;
//! }
//!
//! /// Slot rects for a layout-first grid inside `content`, row-major (Four: TL, TR, BL, BR).
//! /// Slots never overlap, stay inside `content`, and the first/last slots touch its edges.
//! pub fn grid_slot_rects(content: Rect, preset: GridPreset) -> Vec<Rect>;
//!
//! // crates/atlasterm-app/src/shell_model.rs  (atlasterm_app_lib::shell_model)
//! pub const RENAME_HOLD_MS: u64 = 3_000;
//!
//! /// Sidebar 3 s press-and-hold inline rename (never double-click). Time is injected (ms).
//! #[derive(Debug, Clone, Default)]
//! pub struct HoldToRename { .. }
//! impl HoldToRename {
//!     pub fn new() -> Self;
//!     pub fn press(&mut self, target: &str, pos: Point, now_ms: u64);
//!     /// Movement beyond the ui_kit hold tolerance (4 DIP) cancels the pending hold.
//!     pub fn pointer_move(&mut self, pos: Point);
//!     /// Returns `Some(target)` exactly once, when a still-held press reaches 3 s; rename begins.
//!     pub fn poll(&mut self, now_ms: u64) -> Option<String>;
//!     /// Release before 3 s cancels (plain click); release at >= 3 s enters rename if `poll`
//!     /// had not already done so.
//!     pub fn release(&mut self, now_ms: u64);
//!     /// Progressive tint fill in [0, 1]; 0 when no hold is pending.
//!     pub fn progress(&self, now_ms: u64) -> f32;
//!     /// Target currently in inline-rename mode.
//!     pub fn renaming(&self) -> Option<&str>;
//!     /// Leave rename mode (commit or Escape).
//!     pub fn finish_rename(&mut self);
//! }
//! ```

mod shell_layout {
    use atlasterm_app_lib::shell_layout::{
        grid_slot_rects, GridPreset, ShellHit, ShellLayout, ShellLayoutInput, ToolbarButton,
        INSPECTOR_DEFAULT_WIDTH, SIDEBAR_DEFAULT_WIDTH, STATUS_BAR_HEIGHT, TAB_BAR_HEIGHT,
        TOOLBAR_HEIGHT, UPDATE_BANNER_HEIGHT,
    };
    use atlasterm_core::ui_kit::{Point, Rect};

    const W: f32 = 1280.0;
    const H: f32 = 800.0;
    const EPS: f32 = 0.51;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() <= EPS
    }

    fn assert_close(a: f32, b: f32, what: &str) {
        assert!(close(a, b), "{what}: {a} != {b}");
    }

    fn inside(inner: &Rect, outer: &Rect) -> bool {
        inner.left() >= outer.left() - EPS
            && inner.top() >= outer.top() - EPS
            && inner.right() <= outer.right() + EPS
            && inner.bottom() <= outer.bottom() + EPS
    }

    fn overlaps(a: &Rect, b: &Rect) -> bool {
        a.left() < b.right() - EPS
            && b.left() < a.right() - EPS
            && a.top() < b.bottom() - EPS
            && b.top() < a.bottom() - EPS
    }

    fn mid(r: &Rect) -> Point {
        r.center()
    }

    fn default_layout() -> ShellLayout {
        ShellLayout::compute(&ShellLayoutInput::new(W, H))
    }

    // ---- constants -------------------------------------------------------------------------

    #[test]
    fn shell_layout_spec_dimensions() {
        assert_eq!(UPDATE_BANNER_HEIGHT, 28.0);
        assert_eq!(TOOLBAR_HEIGHT, 44.0);
        assert_eq!(SIDEBAR_DEFAULT_WIDTH, 220.0);
        assert_eq!(INSPECTOR_DEFAULT_WIDTH, 300.0);
        const { assert!(TAB_BAR_HEIGHT > 0.0) };
        const { assert!(STATUS_BAR_HEIGHT > 0.0) };
    }

    #[test]
    fn shell_layout_input_defaults() {
        let input = ShellLayoutInput::new(W, H);
        assert_eq!(input.width, W);
        assert_eq!(input.height, H);
        assert!(!input.banner_visible);
        assert!(input.sidebar_visible);
        assert!(input.inspector_visible);
        assert_eq!(input.sidebar_width, 220.0);
        assert_eq!(input.inspector_width, 300.0);
    }

    // ---- column geometry -------------------------------------------------------------------

    #[test]
    fn shell_layout_toolbar_spans_full_width_at_44() {
        let l = default_layout();
        assert_eq!(l.toolbar, Rect::new(0.0, 0.0, W, 44.0));
    }

    #[test]
    fn shell_layout_three_columns_at_default_widths() {
        let l = default_layout();
        let sidebar = l.sidebar.expect("sidebar visible by default");
        let inspector = l.inspector.expect("inspector visible by default");

        assert_close(sidebar.x, 0.0, "sidebar x");
        assert_close(sidebar.y, 44.0, "sidebar y");
        assert_close(sidebar.width, 220.0, "sidebar width");
        assert_close(sidebar.bottom(), H, "sidebar bottom");

        assert_close(inspector.right(), W, "inspector right");
        assert_close(inspector.y, 44.0, "inspector y");
        assert_close(inspector.width, 300.0, "inspector width");
        assert_close(inspector.bottom(), H, "inspector bottom");

        assert_close(l.center.x, 220.0, "center x");
        assert_close(l.center.y, 44.0, "center y");
        assert_close(l.center.width, W - 220.0 - 300.0, "center width");
        assert_close(l.center.bottom(), H, "center bottom");
    }

    #[test]
    fn shell_layout_center_stack_without_banner() {
        let l = default_layout();
        assert!(l.banner.is_none());
        assert_close(l.tab_bar.y, 44.0, "tab bar directly under toolbar");
        assert_close(l.tab_bar.height, TAB_BAR_HEIGHT, "tab bar height");
        assert_close(l.tab_bar.x, l.center.x, "tab bar x");
        assert_close(l.tab_bar.width, l.center.width, "tab bar width");

        assert_close(l.content.y, l.tab_bar.bottom(), "content under tab bar");
        assert_close(l.content.x, l.center.x, "content x");
        assert_close(l.content.width, l.center.width, "content width");
        assert_close(l.content.bottom(), l.status_bar.y, "content above status bar");

        assert_close(l.status_bar.height, STATUS_BAR_HEIGHT, "status bar height");
        assert_close(l.status_bar.bottom(), H, "status bar at bottom");
        assert!(inside(&l.status_bar, &Rect::new(0.0, 0.0, W, H)));
    }

    #[test]
    fn shell_layout_banner_is_28_above_the_tab_bar() {
        let mut input = ShellLayoutInput::new(W, H);
        input.banner_visible = true;
        let l = ShellLayout::compute(&input);
        let banner = l.banner.expect("banner visible");

        assert_close(banner.height, 28.0, "banner height");
        assert_close(banner.y, 44.0, "banner under toolbar");
        assert_close(banner.x, l.center.x, "banner x");
        assert_close(banner.width, l.center.width, "banner width");
        assert_close(l.tab_bar.y, 44.0 + 28.0, "tab bar pushed down by banner");
        assert_close(l.content.y, l.tab_bar.bottom(), "content under tab bar");

        // Content shrinks by exactly the banner height.
        let plain = default_layout();
        assert_close(plain.content.height - l.content.height, 28.0, "content shrink");
        // Side columns are unaffected.
        assert_eq!(l.sidebar, plain.sidebar);
        assert_eq!(l.inspector, plain.inspector);
    }

    #[test]
    fn shell_layout_sidebar_toggle_hides_sidebar_and_widens_center() {
        let mut input = ShellLayoutInput::new(W, H);
        input.sidebar_visible = false;
        let l = ShellLayout::compute(&input);
        assert!(l.sidebar.is_none());
        assert_close(l.center.x, 0.0, "center x");
        assert_close(l.center.width, W - 300.0, "center width");
        assert_close(l.inspector.unwrap().width, 300.0, "inspector width");
        assert_close(l.content.x, 0.0, "content x");
    }

    #[test]
    fn shell_layout_inspector_toggle_hides_inspector_and_widens_center() {
        let mut input = ShellLayoutInput::new(W, H);
        input.inspector_visible = false;
        let l = ShellLayout::compute(&input);
        assert!(l.inspector.is_none());
        assert_close(l.center.x, 220.0, "center x");
        assert_close(l.center.right(), W, "center right");
        assert_close(l.content.right(), W, "content right");
    }

    #[test]
    fn shell_layout_both_panels_hidden_gives_full_width_center() {
        let mut input = ShellLayoutInput::new(W, H);
        input.sidebar_visible = false;
        input.inspector_visible = false;
        let l = ShellLayout::compute(&input);
        assert!(l.sidebar.is_none() && l.inspector.is_none());
        assert_close(l.center.x, 0.0, "center x");
        assert_close(l.center.width, W, "center width");
        // Toolbar still spans the full width and keeps both toggle buttons.
        assert_eq!(l.toolbar, Rect::new(0.0, 0.0, W, 44.0));
        assert!(inside(&l.sidebar_toggle, &l.toolbar));
        assert!(inside(&l.inspector_toggle, &l.toolbar));
    }

    #[test]
    fn shell_layout_custom_panel_widths_are_respected() {
        let mut input = ShellLayoutInput::new(W, H);
        input.sidebar_width = 280.0;
        input.inspector_width = 340.0;
        let l = ShellLayout::compute(&input);
        assert_close(l.sidebar.unwrap().width, 280.0, "sidebar width");
        assert_close(l.inspector.unwrap().width, 340.0, "inspector width");
        assert_close(l.center.x, 280.0, "center x");
        assert_close(l.center.width, W - 280.0 - 340.0, "center width");
    }

    // ---- toolbar buttons -------------------------------------------------------------------

    #[test]
    fn shell_layout_toolbar_buttons_are_inside_toolbar_and_disjoint() {
        let l = default_layout();
        let mut buttons = vec![
            ("sidebar_toggle", l.sidebar_toggle),
            ("new_session", l.new_session),
            ("expand", l.expand),
            ("settings", l.settings),
            ("inspector_toggle", l.inspector_toggle),
        ];
        for (i, r) in l.layout_buttons.iter().enumerate() {
            buttons.push((["layout2", "layout2s", "layout3", "layout4"][i], *r));
        }
        for (name, r) in &buttons {
            assert!(!r.is_empty(), "{name} empty");
            assert!(inside(r, &l.toolbar), "{name} outside toolbar: {r:?}");
        }
        for (i, (a_name, a)) in buttons.iter().enumerate() {
            for (b_name, b) in &buttons[i + 1..] {
                assert!(!overlaps(a, b), "{a_name} overlaps {b_name}");
            }
        }
    }

    #[test]
    fn shell_layout_toolbar_button_order() {
        let l = default_layout();
        // Sidebar toggle is leftmost, inspector toggle rightmost.
        let all = [
            l.sidebar_toggle,
            l.new_session,
            l.layout_buttons[0],
            l.layout_buttons[1],
            l.layout_buttons[2],
            l.layout_buttons[3],
            l.expand,
            l.settings,
            l.inspector_toggle,
        ];
        for r in &all[1..] {
            assert!(l.sidebar_toggle.x < r.x, "sidebar toggle must be leftmost");
        }
        for r in &all[..all.len() - 1] {
            assert!(l.inspector_toggle.x > r.x, "inspector toggle must be rightmost");
        }
        // Layout group reads 2 · 2 stacked · 3 · 4 left to right.
        for pair in l.layout_buttons.windows(2) {
            assert!(pair[0].right() <= pair[1].left() + EPS, "layout buttons out of order");
        }
        assert!(l.sidebar_toggle.right() <= l.new_session.left() + EPS);
    }

    #[test]
    fn shell_layout_toolbar_toggles_keep_working_when_panels_hidden() {
        let mut input = ShellLayoutInput::new(W, H);
        input.sidebar_visible = false;
        input.inspector_visible = false;
        let l = ShellLayout::compute(&input);
        assert_eq!(
            l.hit_test(mid(&l.sidebar_toggle)),
            Some(ShellHit::ToolbarButton(ToolbarButton::SidebarToggle))
        );
        assert_eq!(
            l.hit_test(mid(&l.inspector_toggle)),
            Some(ShellHit::ToolbarButton(ToolbarButton::InspectorToggle))
        );
    }

    // ---- hit testing -----------------------------------------------------------------------

    #[test]
    fn shell_layout_hit_test_toolbar_buttons() {
        let l = default_layout();
        let cases = [
            (l.sidebar_toggle, ToolbarButton::SidebarToggle),
            (l.new_session, ToolbarButton::NewSession),
            (l.layout_buttons[0], ToolbarButton::Layout(GridPreset::Two)),
            (l.layout_buttons[1], ToolbarButton::Layout(GridPreset::TwoStacked)),
            (l.layout_buttons[2], ToolbarButton::Layout(GridPreset::Three)),
            (l.layout_buttons[3], ToolbarButton::Layout(GridPreset::Four)),
            (l.expand, ToolbarButton::Expand),
            (l.settings, ToolbarButton::Settings),
            (l.inspector_toggle, ToolbarButton::InspectorToggle),
        ];
        for (rect, button) in cases {
            assert_eq!(l.hit_test(mid(&rect)), Some(ShellHit::ToolbarButton(button)), "{button:?}");
        }
    }

    #[test]
    fn shell_layout_hit_test_panels() {
        let mut input = ShellLayoutInput::new(W, H);
        input.banner_visible = true;
        let l = ShellLayout::compute(&input);
        let sidebar = l.sidebar.unwrap();
        let inspector = l.inspector.unwrap();

        assert_eq!(l.hit_test(Point::new(sidebar.x + 100.0, 300.0)), Some(ShellHit::Sidebar));
        assert_eq!(l.hit_test(mid(&inspector)), Some(ShellHit::Inspector));
        assert_eq!(l.hit_test(mid(&l.banner.unwrap())), Some(ShellHit::Banner));
        assert_eq!(l.hit_test(mid(&l.tab_bar)), Some(ShellHit::TabBar));
        assert_eq!(l.hit_test(mid(&l.content)), Some(ShellHit::Content));
        assert_eq!(l.hit_test(mid(&l.status_bar)), Some(ShellHit::StatusBar));

        // A toolbar point that is not on any button.
        let gap = Point::new(
            (l.layout_buttons[3].right() + l.expand.left()) / 2.0,
            l.toolbar.bottom() - 1.0,
        );
        if !l.expand.contains(gap) && !l.layout_buttons[3].contains(gap) {
            assert_eq!(l.hit_test(gap), Some(ShellHit::Toolbar));
        }
    }

    #[test]
    fn shell_layout_hit_test_outside_window_is_none() {
        let l = default_layout();
        assert_eq!(l.hit_test(Point::new(-5.0, 100.0)), None);
        assert_eq!(l.hit_test(Point::new(W + 5.0, 100.0)), None);
        assert_eq!(l.hit_test(Point::new(100.0, H + 5.0)), None);
    }

    #[test]
    fn shell_layout_resizer_bands_sit_on_panel_edges() {
        let l = default_layout();
        let s_edge = l.sidebar.unwrap().right();
        let i_edge = l.inspector.unwrap().left();
        let y = l.content.center().y;
        for dx in [-1.0, 0.0, 1.0] {
            assert_eq!(
                l.hit_test(Point::new(s_edge + dx, y)),
                Some(ShellHit::SidebarResizer),
                "sidebar edge {dx}"
            );
            assert_eq!(
                l.hit_test(Point::new(i_edge + dx, y)),
                Some(ShellHit::InspectorResizer),
                "inspector edge {dx}"
            );
        }
        // Well away from the edge is the panel itself.
        assert_eq!(l.hit_test(Point::new(s_edge - 20.0, y)), Some(ShellHit::Sidebar));
        assert_eq!(l.hit_test(Point::new(i_edge + 20.0, y)), Some(ShellHit::Inspector));
    }

    #[test]
    fn shell_layout_no_resizers_when_panels_hidden() {
        let mut input = ShellLayoutInput::new(W, H);
        input.sidebar_visible = false;
        input.inspector_visible = false;
        let l = ShellLayout::compute(&input);
        let y = l.content.center().y;
        for x in [0.0, 1.0, 220.0, W - 300.0, W - 1.0] {
            let hit = l.hit_test(Point::new(x, y));
            assert_ne!(hit, Some(ShellHit::SidebarResizer), "x={x}");
            assert_ne!(hit, Some(ShellHit::InspectorResizer), "x={x}");
            assert_ne!(hit, Some(ShellHit::Sidebar), "x={x}");
            assert_ne!(hit, Some(ShellHit::Inspector), "x={x}");
        }
    }

    // ---- grid slots ------------------------------------------------------------------------

    fn content() -> Rect {
        Rect::new(220.0, 80.0, 760.0, 600.0)
    }

    fn assert_slots_sane(slots: &[Rect], content: &Rect) {
        for (i, s) in slots.iter().enumerate() {
            assert!(!s.is_empty(), "slot {i} empty");
            assert!(inside(s, content), "slot {i} outside content: {s:?}");
        }
        for i in 0..slots.len() {
            for j in i + 1..slots.len() {
                assert!(!overlaps(&slots[i], &slots[j]), "slot {i} overlaps slot {j}");
            }
        }
    }

    #[test]
    fn shell_layout_grid_two_side_by_side() {
        let c = content();
        let s = grid_slot_rects(c, GridPreset::Two);
        assert_eq!(s.len(), 2);
        assert_slots_sane(&s, &c);
        assert_close(s[0].x, c.x, "left edge");
        assert_close(s[1].right(), c.right(), "right edge");
        assert!(s[0].right() <= s[1].left() + EPS, "left slot first");
        assert_close(s[0].width, s[1].width, "equal widths");
        for r in &s {
            assert_close(r.y, c.y, "top");
            assert_close(r.height, c.height, "full height");
        }
        assert!(s[0].width >= c.width / 2.0 - 4.0, "slots fill the width");
    }

    #[test]
    fn shell_layout_grid_two_stacked() {
        let c = content();
        let s = grid_slot_rects(c, GridPreset::TwoStacked);
        assert_eq!(s.len(), 2);
        assert_slots_sane(&s, &c);
        assert_close(s[0].y, c.y, "top edge");
        assert_close(s[1].bottom(), c.bottom(), "bottom edge");
        assert!(s[0].bottom() <= s[1].top() + EPS, "top slot first");
        assert_close(s[0].height, s[1].height, "equal heights");
        for r in &s {
            assert_close(r.x, c.x, "left");
            assert_close(r.width, c.width, "full width");
        }
        assert!(s[0].height >= c.height / 2.0 - 4.0, "slots fill the height");
    }

    #[test]
    fn shell_layout_grid_three_columns() {
        let c = content();
        let s = grid_slot_rects(c, GridPreset::Three);
        assert_eq!(s.len(), 3);
        assert_slots_sane(&s, &c);
        assert_close(s[0].x, c.x, "left edge");
        assert_close(s[2].right(), c.right(), "right edge");
        for pair in s.windows(2) {
            assert!(pair[0].right() <= pair[1].left() + EPS, "columns left to right");
            assert_close(pair[0].width, pair[1].width, "equal widths");
        }
        for r in &s {
            assert_close(r.y, c.y, "top");
            assert_close(r.height, c.height, "full height");
            assert!(r.width >= c.width / 3.0 - 4.0, "slots fill the width");
        }
    }

    #[test]
    fn shell_layout_grid_four_is_two_by_two_row_major() {
        let c = content();
        let s = grid_slot_rects(c, GridPreset::Four);
        assert_eq!(s.len(), 4);
        assert_slots_sane(&s, &c);
        let (tl, tr, bl, br) = (s[0], s[1], s[2], s[3]);

        assert_close(tl.x, c.x, "TL x");
        assert_close(tl.y, c.y, "TL y");
        assert_close(tr.right(), c.right(), "TR right");
        assert_close(tr.y, c.y, "TR y");
        assert_close(bl.x, c.x, "BL x");
        assert_close(bl.bottom(), c.bottom(), "BL bottom");
        assert_close(br.right(), c.right(), "BR right");
        assert_close(br.bottom(), c.bottom(), "BR bottom");

        assert!(tl.right() <= tr.left() + EPS && bl.right() <= br.left() + EPS);
        assert!(tl.bottom() <= bl.top() + EPS && tr.bottom() <= br.top() + EPS);
        for r in &s[1..] {
            assert_close(r.width, tl.width, "equal widths");
            assert_close(r.height, tl.height, "equal heights");
        }
        assert!(tl.width >= c.width / 2.0 - 4.0 && tl.height >= c.height / 2.0 - 4.0);
    }

    #[test]
    fn shell_layout_grid_slots_follow_content_origin() {
        let a = Rect::new(0.0, 0.0, 800.0, 600.0);
        let b = a.translate(150.0, 70.0);
        for preset in [GridPreset::Two, GridPreset::TwoStacked, GridPreset::Three, GridPreset::Four] {
            let sa = grid_slot_rects(a, preset);
            let sb = grid_slot_rects(b, preset);
            assert_eq!(sa.len(), sb.len());
            for (ra, rb) in sa.iter().zip(&sb) {
                assert_close(rb.x - ra.x, 150.0, "x offset");
                assert_close(rb.y - ra.y, 70.0, "y offset");
                assert_close(rb.width, ra.width, "width");
                assert_close(rb.height, ra.height, "height");
            }
        }
    }

    #[test]
    fn shell_layout_grid_slots_fit_the_computed_content_rect() {
        let l = default_layout();
        for preset in [GridPreset::Two, GridPreset::TwoStacked, GridPreset::Three, GridPreset::Four] {
            let slots = grid_slot_rects(l.content, preset);
            assert_slots_sane(&slots, &l.content);
            for s in &slots {
                assert_eq!(l.hit_test(s.center()), Some(ShellHit::Content), "{preset:?}");
            }
        }
    }
}

mod shell_rename {
    use atlasterm_app_lib::shell_model::{HoldToRename, RENAME_HOLD_MS};
    use atlasterm_core::ui_kit::Point;

    /// Fake clock: tests advance time explicitly.
    struct FakeClock(u64);
    impl FakeClock {
        fn now(&self) -> u64 {
            self.0
        }
        fn advance(&mut self, ms: u64) -> u64 {
            self.0 += ms;
            self.0
        }
    }

    const P: Point = Point::new(40.0, 120.0);

    #[test]
    fn shell_rename_hold_duration_is_three_seconds() {
        assert_eq!(RENAME_HOLD_MS, 3_000);
    }

    #[test]
    fn shell_rename_idle_state() {
        let mut r = HoldToRename::new();
        assert_eq!(r.renaming(), None);
        assert_eq!(r.progress(0), 0.0);
        assert_eq!(r.poll(10_000), None);
    }

    #[test]
    fn shell_rename_release_before_three_seconds_cancels() {
        let mut clock = FakeClock(1_000);
        let mut r = HoldToRename::new();
        r.press("section-a", P, clock.now());
        assert_eq!(r.poll(clock.advance(1_500)), None);
        clock.advance(1_499); // 2 999 ms held
        assert_eq!(r.poll(clock.now()), None);
        r.release(clock.now());
        assert_eq!(r.renaming(), None);
        assert_eq!(r.progress(clock.now()), 0.0, "tint resets on release");
        // Time passing after release never starts a rename.
        assert_eq!(r.poll(clock.advance(5_000)), None);
        assert_eq!(r.renaming(), None);
    }

    #[test]
    fn shell_rename_progress_fills_over_three_seconds() {
        let mut clock = FakeClock(0);
        let mut r = HoldToRename::new();
        r.press("section-a", P, clock.now());
        assert!(r.progress(clock.now()) < 0.01);
        let half = r.progress(clock.advance(1_500));
        assert!((half - 0.5).abs() < 0.01, "half-way progress was {half}");
        let later = r.progress(clock.advance(750));
        assert!(later > half && later < 1.0, "progress must grow monotonically: {later}");
        assert_eq!(r.renaming(), None, "progress alone does not rename");
    }

    #[test]
    fn shell_rename_holding_three_seconds_enters_rename_once() {
        let mut clock = FakeClock(500);
        let mut r = HoldToRename::new();
        r.press("section-a", P, clock.now());
        assert_eq!(r.poll(clock.advance(2_999)), None);
        assert_eq!(r.renaming(), None);
        assert_eq!(r.poll(clock.advance(1)), Some("section-a".to_string()));
        assert_eq!(r.renaming(), Some("section-a"));
        // Reported exactly once.
        assert_eq!(r.poll(clock.advance(100)), None);
        // Releasing after the rename started keeps the inline editor open.
        r.release(clock.advance(200));
        assert_eq!(r.renaming(), Some("section-a"));
    }

    #[test]
    fn shell_rename_release_at_or_after_three_seconds_enters_rename() {
        for held in [3_000u64, 3_400, 10_000] {
            let mut clock = FakeClock(0);
            let mut r = HoldToRename::new();
            r.press("section-b", P, clock.now());
            // No poll in between (e.g. the timer message was coalesced away).
            r.release(clock.advance(held));
            assert_eq!(r.renaming(), Some("section-b"), "held {held} ms");
        }
    }

    #[test]
    fn shell_rename_double_click_does_not_rename() {
        let mut clock = FakeClock(0);
        let mut r = HoldToRename::new();
        r.press("section-a", P, clock.now());
        r.release(clock.advance(80));
        r.press("section-a", P, clock.advance(120));
        r.release(clock.advance(80));
        assert_eq!(r.renaming(), None);
        assert_eq!(r.poll(clock.advance(5_000)), None);
        assert_eq!(r.renaming(), None);
    }

    #[test]
    fn shell_rename_moving_the_pointer_cancels_the_hold() {
        let mut clock = FakeClock(0);
        let mut r = HoldToRename::new();
        r.press("section-a", P, clock.now());
        clock.advance(1_000);
        r.pointer_move(Point::new(P.x + 2.0, P.y + 1.0)); // within tolerance
        assert!(r.progress(clock.now()) > 0.0, "small jitter keeps the hold");
        r.pointer_move(Point::new(P.x + 30.0, P.y)); // a drag
        assert_eq!(r.progress(clock.now()), 0.0);
        assert_eq!(r.poll(clock.advance(5_000)), None);
        r.release(clock.now());
        assert_eq!(r.renaming(), None);
    }

    #[test]
    fn shell_rename_new_press_restarts_the_timer() {
        let mut clock = FakeClock(0);
        let mut r = HoldToRename::new();
        r.press("section-a", P, clock.now());
        r.release(clock.advance(2_000));
        r.press("section-b", P, clock.advance(10));
        assert_eq!(r.poll(clock.advance(2_000)), None, "first press time must not carry over");
        assert_eq!(r.poll(clock.advance(1_000)), Some("section-b".to_string()));
        assert_eq!(r.renaming(), Some("section-b"));
    }

    #[test]
    fn shell_rename_finish_leaves_rename_mode() {
        let mut clock = FakeClock(0);
        let mut r = HoldToRename::new();
        r.press("section-a", P, clock.now());
        assert!(r.poll(clock.advance(3_000)).is_some());
        r.release(clock.advance(10));
        r.finish_rename();
        assert_eq!(r.renaming(), None);
        // A short click afterwards does not re-enter rename.
        r.press("section-a", P, clock.advance(100));
        r.release(clock.advance(100));
        assert_eq!(r.renaming(), None);
    }
}
