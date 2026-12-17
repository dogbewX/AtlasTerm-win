//! Pure render-surface types for a terminal viewport snapshot and theme color resolution.
//!
//! The VT emulator (owned by the app crate) converts its screen into these types so
//! native renderers, selection and screen readers never depend on the emulator itself.

use crate::theme::{Rgb, TerminalTheme};
use serde::{Deserialize, Serialize};
use std::ops::{BitOr, BitOrAssign};

/// Hand-rolled bit flags describing per-cell text attributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct CellAttrs(u8);

impl CellAttrs {
    pub const BOLD: Self = Self(1 << 0);
    pub const ITALIC: Self = Self(1 << 1);
    pub const UNDERLINE: Self = Self(1 << 2);
    pub const INVERSE: Self = Self(1 << 3);
    pub const DIM: Self = Self(1 << 4);
    /// The first cell of a double-width glyph.
    pub const WIDE: Self = Self(1 << 5);
    /// The trailing placeholder cell of a double-width glyph.
    pub const WIDE_CONTINUATION: Self = Self(1 << 6);

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & 0x7F)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    pub fn set(&mut self, other: Self, on: bool) {
        if on {
            self.insert(other);
        } else {
            self.remove(other);
        }
    }
}

impl BitOr for CellAttrs {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for CellAttrs {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// An unresolved VT color as reported by the emulator (mirrors `vt100::Color`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum CellColor {
    #[default]
    Default,
    Idx(u8),
    Rgb(u8, u8, u8),
}

/// One fully resolved grid cell ready for drawing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderCell {
    /// Grapheme cluster shown in the cell; empty for blank cells and wide continuations.
    pub text: String,
    pub fg: Rgb,
    pub bg: Rgb,
    pub attrs: CellAttrs,
}

impl RenderCell {
    /// A blank cell painted with the theme's default colors.
    pub fn blank(theme: &TerminalTheme) -> Self {
        Self {
            text: String::new(),
            fg: theme.foreground,
            bg: theme.background,
            attrs: CellAttrs::empty(),
        }
    }

    /// Builds a cell, resolving raw VT colors against `theme`.
    pub fn resolve(
        text: impl Into<String>,
        fg: CellColor,
        bg: CellColor,
        attrs: CellAttrs,
        theme: &TerminalTheme,
    ) -> Self {
        let (fg, bg) = resolve_cell_colors(fg, bg, attrs, theme);
        Self {
            text: text.into(),
            fg,
            bg,
            attrs,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CursorSnapshot {
    pub row: u16,
    pub col: u16,
    pub visible: bool,
}

/// xterm mouse reporting mode requested by the running application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum MouseTrackingMode {
    #[default]
    None,
    /// `?9h` — button presses only.
    X10,
    /// `?1000h` — presses and releases.
    Vt200,
    /// `?1002h` — presses, releases and motion while a button is held.
    ButtonEvent,
    /// `?1003h` — presses, releases and all motion.
    AnyEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MouseCaptureState {
    pub mode: MouseTrackingMode,
    pub sgr_encoding: bool,
    pub alternate_screen: bool,
    pub bracketed_paste: bool,
}

/// Immutable view of a pane's visible viewport.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSurfaceSnapshot {
    pub rows: u16,
    pub cols: u16,
    /// Row-major, exactly `rows * cols` cells.
    pub cells: Vec<RenderCell>,
    pub cursor: CursorSnapshot,
    /// Number of lines the viewport is scrolled back from the live screen (0 = live).
    pub scrollback_offset: usize,
    pub title: String,
    pub mouse: MouseCaptureState,
    pub generation: u64,
}

impl TerminalSurfaceSnapshot {
    /// A blank snapshot of the given size using the theme's default colors.
    pub fn blank(rows: u16, cols: u16, theme: &TerminalTheme) -> Self {
        Self {
            rows,
            cols,
            cells: vec![RenderCell::blank(theme); usize::from(rows) * usize::from(cols)],
            cursor: CursorSnapshot {
                row: 0,
                col: 0,
                visible: true,
            },
            scrollback_offset: 0,
            title: String::new(),
            mouse: MouseCaptureState::default(),
            generation: 0,
        }
    }

    pub fn cell(&self, row: u16, col: u16) -> Option<&RenderCell> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        self.cells
            .get(usize::from(row) * usize::from(self.cols) + usize::from(col))
    }

    /// The cells of one viewport row, or an empty slice when out of range.
    pub fn row_cells(&self, row: u16) -> &[RenderCell] {
        if row >= self.rows {
            return &[];
        }
        let cols = usize::from(self.cols);
        let start = usize::from(row) * cols;
        self.cells.get(start..start + cols).unwrap_or(&[])
    }
}

/// xterm's default 16-color palette, used when a theme defines fewer than 16 ANSI colors.
const XTERM_ANSI: [Rgb; 16] = [
    Rgb::new(0x00, 0x00, 0x00),
    Rgb::new(0xCD, 0x00, 0x00),
    Rgb::new(0x00, 0xCD, 0x00),
    Rgb::new(0xCD, 0xCD, 0x00),
    Rgb::new(0x00, 0x00, 0xEE),
    Rgb::new(0xCD, 0x00, 0xCD),
    Rgb::new(0x00, 0xCD, 0xCD),
    Rgb::new(0xE5, 0xE5, 0xE5),
    Rgb::new(0x7F, 0x7F, 0x7F),
    Rgb::new(0xFF, 0x00, 0x00),
    Rgb::new(0x00, 0xFF, 0x00),
    Rgb::new(0xFF, 0xFF, 0x00),
    Rgb::new(0x5C, 0x5C, 0xFF),
    Rgb::new(0xFF, 0x00, 0xFF),
    Rgb::new(0x00, 0xFF, 0xFF),
    Rgb::new(0xFF, 0xFF, 0xFF),
];

const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// Resolves a 256-color palette index: theme ANSI 0..=15, 6×6×6 cube 16..=231, grayscale 232..=255.
pub fn indexed_color(idx: u8, theme: &TerminalTheme) -> Rgb {
    match idx {
        0..=15 => theme
            .ansi
            .get(usize::from(idx))
            .copied()
            .unwrap_or(XTERM_ANSI[usize::from(idx)]),
        16..=231 => {
            let i = idx - 16;
            Rgb::new(
                CUBE_LEVELS[usize::from(i / 36)],
                CUBE_LEVELS[usize::from((i / 6) % 6)],
                CUBE_LEVELS[usize::from(i % 6)],
            )
        }
        232..=255 => {
            let level = 8 + 10 * (idx - 232);
            Rgb::new(level, level, level)
        }
    }
}

fn blend_half(a: Rgb, b: Rgb) -> Rgb {
    let mix = |x: u8, y: u8| ((u16::from(x) + u16::from(y)) / 2) as u8;
    Rgb::new(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b))
}

/// Resolves a cell's foreground/background against `theme`.
///
/// Rules: BOLD promotes indexed fg 0..=7 to its bright 8..=15 variant; DIM blends the fg halfway
/// toward the bg; INVERSE swaps the final fg and bg.
pub fn resolve_cell_colors(
    fg: CellColor,
    bg: CellColor,
    attrs: CellAttrs,
    theme: &TerminalTheme,
) -> (Rgb, Rgb) {
    let mut fg_rgb = match fg {
        CellColor::Default => theme.foreground,
        CellColor::Idx(i) if attrs.contains(CellAttrs::BOLD) && i < 8 => {
            indexed_color(i + 8, theme)
        }
        CellColor::Idx(i) => indexed_color(i, theme),
        CellColor::Rgb(r, g, b) => Rgb::new(r, g, b),
    };
    let bg_rgb = match bg {
        CellColor::Default => theme.background,
        CellColor::Idx(i) => indexed_color(i, theme),
        CellColor::Rgb(r, g, b) => Rgb::new(r, g, b),
    };
    if attrs.contains(CellAttrs::DIM) {
        fg_rgb = blend_half(fg_rgb, bg_rgb);
    }
    if attrs.contains(CellAttrs::INVERSE) {
        (bg_rgb, fg_rgb)
    } else {
        (fg_rgb, bg_rgb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> TerminalTheme {
        TerminalTheme::atlas_dark()
    }

    #[test]
    fn cell_attrs_flag_operations() {
        let mut a = CellAttrs::BOLD | CellAttrs::INVERSE;
        assert!(a.contains(CellAttrs::BOLD));
        assert!(a.contains(CellAttrs::INVERSE));
        assert!(!a.contains(CellAttrs::DIM));
        a.set(CellAttrs::DIM, true);
        a.remove(CellAttrs::BOLD);
        assert!(a.contains(CellAttrs::DIM) && !a.contains(CellAttrs::BOLD));
        assert!(CellAttrs::empty().is_empty());
        assert_eq!(
            CellAttrs::from_bits(CellAttrs::WIDE.bits()),
            CellAttrs::WIDE
        );
    }

    #[test]
    fn default_colors_use_theme_foreground_and_background() {
        let t = theme();
        let (fg, bg) = resolve_cell_colors(
            CellColor::Default,
            CellColor::Default,
            CellAttrs::empty(),
            &t,
        );
        assert_eq!((fg, bg), (t.foreground, t.background));
    }

    #[test]
    fn ansi_indices_resolve_against_theme() {
        let t = theme();
        for i in 0..16u8 {
            assert_eq!(indexed_color(i, &t), t.ansi[usize::from(i)]);
        }
        let mut short = t.clone();
        short.ansi.clear();
        assert_eq!(indexed_color(1, &short), Rgb::new(0xCD, 0, 0));
    }

    #[test]
    fn color_cube_and_grayscale_ramp() {
        let t = theme();
        assert_eq!(indexed_color(16, &t), Rgb::new(0, 0, 0));
        assert_eq!(indexed_color(196, &t), Rgb::new(255, 0, 0));
        assert_eq!(indexed_color(21, &t), Rgb::new(0, 0, 255));
        assert_eq!(indexed_color(231, &t), Rgb::new(255, 255, 255));
        assert_eq!(indexed_color(110, &t), Rgb::new(135, 175, 215));
        assert_eq!(indexed_color(232, &t), Rgb::new(8, 8, 8));
        assert_eq!(indexed_color(244, &t), Rgb::new(128, 128, 128));
        assert_eq!(indexed_color(255, &t), Rgb::new(238, 238, 238));
    }

    #[test]
    fn truecolor_passes_through() {
        let t = theme();
        let (fg, bg) = resolve_cell_colors(
            CellColor::Rgb(1, 2, 3),
            CellColor::Rgb(250, 251, 252),
            CellAttrs::empty(),
            &t,
        );
        assert_eq!(fg, Rgb::new(1, 2, 3));
        assert_eq!(bg, Rgb::new(250, 251, 252));
    }

    #[test]
    fn inverse_swaps_resolved_colors() {
        let t = theme();
        let (fg, bg) = resolve_cell_colors(
            CellColor::Default,
            CellColor::Default,
            CellAttrs::INVERSE,
            &t,
        );
        assert_eq!((fg, bg), (t.background, t.foreground));
        let (fg, bg) = resolve_cell_colors(
            CellColor::Rgb(10, 20, 30),
            CellColor::Idx(2),
            CellAttrs::INVERSE,
            &t,
        );
        assert_eq!(fg, t.ansi[2]);
        assert_eq!(bg, Rgb::new(10, 20, 30));
    }

    #[test]
    fn bold_promotes_low_ansi_to_bright() {
        let t = theme();
        let (fg, _) =
            resolve_cell_colors(CellColor::Idx(1), CellColor::Default, CellAttrs::BOLD, &t);
        assert_eq!(fg, t.ansi[9]);
        // Bright and extended indices and truecolor are unchanged by bold.
        let (fg, _) =
            resolve_cell_colors(CellColor::Idx(9), CellColor::Default, CellAttrs::BOLD, &t);
        assert_eq!(fg, t.ansi[9]);
        let (fg, _) =
            resolve_cell_colors(CellColor::Idx(196), CellColor::Default, CellAttrs::BOLD, &t);
        assert_eq!(fg, Rgb::new(255, 0, 0));
        let (fg, _) = resolve_cell_colors(
            CellColor::Rgb(5, 5, 5),
            CellColor::Default,
            CellAttrs::BOLD,
            &t,
        );
        assert_eq!(fg, Rgb::new(5, 5, 5));
        // Background is never brightened.
        let (_, bg) =
            resolve_cell_colors(CellColor::Default, CellColor::Idx(1), CellAttrs::BOLD, &t);
        assert_eq!(bg, t.ansi[1]);
    }

    #[test]
    fn dim_blends_foreground_toward_background() {
        let t = theme();
        let (fg, bg) = resolve_cell_colors(
            CellColor::Rgb(200, 100, 50),
            CellColor::Rgb(0, 0, 0),
            CellAttrs::DIM,
            &t,
        );
        assert_eq!(fg, Rgb::new(100, 50, 25));
        assert_eq!(bg, Rgb::new(0, 0, 0));
        // Dim then inverse: the dimmed fg becomes the bg.
        let (fg, bg) = resolve_cell_colors(
            CellColor::Rgb(200, 100, 50),
            CellColor::Rgb(0, 0, 0),
            CellAttrs::DIM | CellAttrs::INVERSE,
            &t,
        );
        assert_eq!(fg, Rgb::new(0, 0, 0));
        assert_eq!(bg, Rgb::new(100, 50, 25));
    }

    #[test]
    fn snapshot_blank_and_cell_access() {
        let t = theme();
        let mut snap = TerminalSurfaceSnapshot::blank(3, 4, &t);
        assert_eq!(snap.cells.len(), 12);
        snap.cells[5] = RenderCell::resolve(
            "x",
            CellColor::Idx(2),
            CellColor::Default,
            CellAttrs::empty(),
            &t,
        );
        assert_eq!(snap.cell(1, 1).map(|c| c.text.as_str()), Some("x"));
        assert_eq!(snap.cell(1, 1).map(|c| c.fg), Some(t.ansi[2]));
        assert!(snap.cell(3, 0).is_none());
        assert!(snap.cell(0, 4).is_none());
        assert_eq!(snap.row_cells(2).len(), 4);
        assert!(snap.row_cells(3).is_empty());
    }
}
