//! Direct2D terminal grid painter (spec 08 §4).
//!
//! Takes its own [`TermFrame`] input (rows of [`TermCell`]) so it does not depend on the
//! VT engine's snapshot type; the host adapts snapshots into this shape. Run coalescing
//! ([`background_runs`], [`foreground_runs`]) is pure and unit-tested; only
//! [`paint_terminal`] touches Direct2D.

use atlasterm_core::theme::Rgb;
use atlasterm_core::ui_kit::{Point, Rect};

use crate::d2d_painter::{D2DPainter, TermStyle};

/// One terminal cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TermCell {
    pub ch: char,
    pub fg: Rgb,
    pub bg: Rgb,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// First half of a double-width (CJK) glyph; the next cell is its spacer.
    pub wide: bool,
    /// Second half of a double-width glyph; never drawn on its own.
    pub wide_spacer: bool,
}

impl TermCell {
    pub fn blank(fg: Rgb, bg: Rgb) -> Self {
        Self {
            ch: ' ',
            fg,
            bg,
            bold: false,
            italic: false,
            underline: false,
            wide: false,
            wide_spacer: false,
        }
    }
}

/// Half-open column span `[start, end)` on one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowSpan {
    pub row: usize,
    pub start: usize,
    pub end: usize,
}

/// Scrollback position for the thin scrollbar thumb.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollbackInfo {
    /// Lines scrolled up from the live bottom (0 = live view, no thumb).
    pub offset: usize,
    /// Total scrollback lines above the visible screen.
    pub history: usize,
}

/// Everything needed to paint one frame of a terminal pane.
#[derive(Debug, Clone, PartialEq)]
pub struct TermFrame {
    pub rows: Vec<Vec<TermCell>>,
    pub default_bg: Rgb,
    pub cursor: Option<(usize, usize)>,
    pub cursor_color: Rgb,
    pub focused: bool,
    pub selection: Vec<RowSpan>,
    pub selection_color: Rgb,
    pub url_hover: Option<RowSpan>,
    pub scrollback: Option<ScrollbackInfo>,
    pub scrollbar_color: Rgb,
}

/// Coalesced background fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BgRun {
    pub start: usize,
    pub end: usize,
    pub bg: Rgb,
}

/// Coalesced foreground text run starting at column `col`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FgRun {
    pub col: usize,
    pub text: String,
    pub fg: Rgb,
    pub bold: bool,
    pub italic: bool,
}

/// Merges adjacent cells with equal background into runs, skipping `default_bg`
/// (the pane is cleared to it already).
pub fn background_runs(row: &[TermCell], default_bg: Rgb) -> Vec<BgRun> {
    let mut runs: Vec<BgRun> = Vec::new();
    for (col, cell) in row.iter().enumerate() {
        if cell.bg == default_bg {
            continue;
        }
        match runs.last_mut() {
            Some(run) if run.end == col && run.bg == cell.bg => run.end = col + 1,
            _ => runs.push(BgRun {
                start: col,
                end: col + 1,
                bg: cell.bg,
            }),
        }
    }
    runs
}

/// Narrow glyphs the primary monospace font advances by exactly one cell. Anything else
/// (box drawing, powerline, CJK, emoji, fallback fonts) is drawn as its own run so it is
/// pinned to `col * cell_width` and never drifts off the grid.
fn is_grid_safe(ch: char) -> bool {
    (' '..='~').contains(&ch)
}

/// Merges adjacent cells sharing `(fg, bold, italic)` into text runs. Spacers are
/// skipped, blank-only runs dropped and trailing spaces trimmed.
pub fn foreground_runs(row: &[TermCell]) -> Vec<FgRun> {
    let mut runs: Vec<FgRun> = Vec::new();
    let mut next_col = usize::MAX;
    let mut open = false;
    for (col, cell) in row.iter().enumerate() {
        if cell.wide_spacer {
            open = false;
            continue;
        }
        let ch = if cell.ch == '\0' { ' ' } else { cell.ch };
        let safe = is_grid_safe(ch);
        let extend = open
            && safe
            && next_col == col
            && runs
                .last()
                .is_some_and(|r| r.fg == cell.fg && r.bold == cell.bold && r.italic == cell.italic);
        if extend {
            if let Some(run) = runs.last_mut() {
                run.text.push(ch);
            }
        } else {
            if ch == ' ' {
                open = false;
                continue;
            }
            runs.push(FgRun {
                col,
                text: ch.to_string(),
                fg: cell.fg,
                bold: cell.bold,
                italic: cell.italic,
            });
        }
        open = safe;
        next_col = col + 1;
    }
    for run in &mut runs {
        let trimmed = run.text.trim_end_matches(' ').len();
        run.text.truncate(trimmed);
    }
    runs.retain(|r| !r.text.is_empty());
    runs
}

/// Scrollbar thumb geometry `(y, height)` inside a track of `track_height` for the
/// current scrollback position, or `None` when at the live bottom.
pub fn scrollbar_thumb(
    info: ScrollbackInfo,
    visible_rows: usize,
    track_height: f32,
) -> Option<(f32, f32)> {
    if info.offset == 0 || info.history == 0 || visible_rows == 0 {
        return None;
    }
    let total = (info.history + visible_rows) as f32;
    let height = (track_height * visible_rows as f32 / total)
        .max(12.0)
        .min(track_height);
    let top_line = info.history.saturating_sub(info.offset.min(info.history)) as f32;
    let max_top = (info.history) as f32;
    let y = if max_top > 0.0 {
        (track_height - height) * top_line / max_top
    } else {
        0.0
    };
    Some((y, height))
}

const SCROLLBAR_WIDTH: f32 = 4.0;

/// Paints `frame` into `rect` (DIPs). The caller has already begun the frame.
pub fn paint_terminal(painter: &mut D2DPainter, rect: Rect, frame: &TermFrame) {
    let m = painter.metrics();
    let (cw, ch) = (m.cell_width, m.cell_height);
    painter.push_clip(rect);
    painter.fill_rect(rect, frame.default_bg);

    let cell_rect = |row: usize, start: usize, end: usize| {
        Rect::new(
            rect.x + start as f32 * cw,
            rect.y + row as f32 * ch,
            (end - start) as f32 * cw,
            ch,
        )
    };

    for (r, row) in frame.rows.iter().enumerate() {
        for run in background_runs(row, frame.default_bg) {
            painter.fill_rect(cell_rect(r, run.start, run.end), run.bg);
        }
    }
    for span in &frame.selection {
        if span.end > span.start {
            painter.fill_rect_alpha(
                cell_rect(span.row, span.start, span.end),
                frame.selection_color,
                0.45,
            );
        }
    }
    for (r, row) in frame.rows.iter().enumerate() {
        for run in foreground_runs(row) {
            let origin = Point::new(rect.x + run.col as f32 * cw, rect.y + r as f32 * ch);
            let style = TermStyle {
                bold: run.bold,
                italic: run.italic,
            };
            painter.draw_terminal_text(&run.text, origin, style, run.fg);
        }
        // Underlined cells (SGR 4).
        for (c, cell) in row.iter().enumerate() {
            if cell.underline && !cell.wide_spacer {
                let width = if cell.wide { 2 } else { 1 };
                let y = rect.y + r as f32 * ch + m.baseline + 1.5;
                painter.fill_rect(
                    Rect::new(rect.x + c as f32 * cw, y, width as f32 * cw, 1.0),
                    cell.fg,
                );
            }
        }
    }
    if let Some(span) = frame.url_hover {
        if let Some(row) = frame.rows.get(span.row) {
            let color = row
                .get(span.start)
                .map(|c| c.fg)
                .unwrap_or(frame.cursor_color);
            let y = rect.y + span.row as f32 * ch + m.baseline + 1.5;
            let x = rect.x + span.start as f32 * cw;
            painter.fill_rect(
                Rect::new(x, y, (span.end.saturating_sub(span.start)) as f32 * cw, 1.0),
                color,
            );
        }
    }

    if let Some((r, c)) = frame.cursor {
        let cell = frame.rows.get(r).and_then(|row| row.get(c)).copied();
        let width = if cell.is_some_and(|x| x.wide) { 2 } else { 1 };
        let cursor_rect = cell_rect(r, c, c + width);
        if frame.focused {
            painter.fill_rect(cursor_rect, frame.cursor_color);
            if let Some(cell) = cell.filter(|x| x.ch != ' ' && x.ch != '\0' && !x.wide_spacer) {
                let style = TermStyle {
                    bold: cell.bold,
                    italic: cell.italic,
                };
                let origin = Point::new(cursor_rect.x, cursor_rect.y);
                painter.draw_terminal_text(&cell.ch.to_string(), origin, style, cell.bg);
            }
        } else {
            painter.stroke_rect(cursor_rect, frame.cursor_color);
        }
    }

    if let Some(info) = frame.scrollback {
        if let Some((y, h)) = scrollbar_thumb(info, frame.rows.len(), rect.height) {
            let thumb = Rect::new(
                rect.right() - SCROLLBAR_WIDTH - 2.0,
                rect.y + y,
                SCROLLBAR_WIDTH,
                h,
            );
            painter.fill_rounded_rect(thumb, SCROLLBAR_WIDTH / 2.0, frame.scrollbar_color);
        }
    }
    painter.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;

    const FG: Rgb = Rgb::new(0xE6, 0xED, 0xF3);
    const BG: Rgb = Rgb::new(0x0D, 0x11, 0x17);
    const RED: Rgb = Rgb::new(0xFF, 0, 0);

    fn row(text: &str) -> Vec<TermCell> {
        text.chars()
            .map(|ch| TermCell {
                ch,
                ..TermCell::blank(FG, BG)
            })
            .collect()
    }

    #[test]
    fn background_runs_merge_equal_colors_and_skip_default() {
        let mut cells = row("abcdef");
        for c in &mut cells[1..3] {
            c.bg = RED;
        }
        cells[4].bg = RED;
        let runs = background_runs(&cells, BG);
        assert_eq!(
            runs,
            vec![
                BgRun {
                    start: 1,
                    end: 3,
                    bg: RED
                },
                BgRun {
                    start: 4,
                    end: 5,
                    bg: RED
                }
            ]
        );
    }

    #[test]
    fn foreground_runs_split_on_style_and_pin_non_ascii() {
        let mut cells = row("ab cd│x  ");
        cells[3].bold = true;
        cells[4].bold = true;
        let runs = foreground_runs(&cells);
        let summary: Vec<(usize, &str, bool)> = runs
            .iter()
            .map(|r| (r.col, r.text.as_str(), r.bold))
            .collect();
        assert_eq!(
            summary,
            vec![
                (0, "ab", false),
                (3, "cd", true),
                (5, "│", false),
                (6, "x", false)
            ]
        );
    }

    #[test]
    fn wide_cells_occupy_two_columns_and_next_run_starts_after_spacer() {
        let mut cells = row("中 ab");
        cells[0].wide = true;
        cells[1].wide_spacer = true;
        let runs = foreground_runs(&cells);
        assert_eq!(runs[0].col, 0);
        assert_eq!(runs[0].text, "中");
        assert_eq!(runs[1].col, 2);
        assert_eq!(runs[1].text, "ab");
    }

    #[test]
    fn color_change_splits_runs() {
        let mut cells = row("abcd");
        cells[2].fg = RED;
        cells[3].fg = RED;
        let runs = foreground_runs(&cells);
        assert_eq!(runs.len(), 2);
        assert_eq!(
            (runs[1].col, runs[1].text.as_str(), runs[1].fg),
            (2, "cd", RED)
        );
    }

    #[test]
    fn scrollbar_thumb_only_when_scrolled_up() {
        let live = ScrollbackInfo {
            offset: 0,
            history: 100,
        };
        assert!(scrollbar_thumb(live, 20, 400.0).is_none());
        let top = ScrollbackInfo {
            offset: 100,
            history: 100,
        };
        let (y, h) = scrollbar_thumb(top, 20, 400.0).unwrap();
        assert_eq!(y, 0.0);
        assert!(h > 0.0 && h < 400.0);
    }

    #[test]
    fn scrollbar_thumb_mid_scrollback() {
        let eps = 1e-3;
        let mid = ScrollbackInfo {
            offset: 50,
            history: 100,
        };
        let (y, h) = scrollbar_thumb(mid, 20, 400.0).unwrap();
        assert!((h - 400.0 * 20.0 / 120.0).abs() < eps, "h = {h}");
        assert!((h - 66.667).abs() < eps, "h = {h}");
        assert!((y - (400.0 - h) * 50.0 / 100.0).abs() < eps, "y = {y}");
        assert!((y - 166.667).abs() < eps, "y = {y}");
        assert!(0.0 < y);
        assert!(y + h < 400.0);
    }

    #[test]
    fn scrollbar_thumb_short_history() {
        let eps = 1e-3;
        let cases = [(5usize, 0.0f32), (2, 48.0), (1, 64.0)];
        for (offset, expected_y) in cases {
            let info = ScrollbackInfo { offset, history: 5 };
            let (y, h) = scrollbar_thumb(info, 20, 400.0).unwrap();
            assert!((h - 320.0).abs() < eps, "offset {offset}: h = {h}");
            assert!((y - expected_y).abs() < eps, "offset {offset}: y = {y}");
            assert!(h <= 400.0);
            assert!(y >= 0.0);
            assert!(y + h <= 400.0 + eps);
        }
        let top = ScrollbackInfo {
            offset: 5,
            history: 5,
        };
        let (y, _) = scrollbar_thumb(top, 20, 400.0).unwrap();
        assert_eq!(y, 0.0);
    }
}
