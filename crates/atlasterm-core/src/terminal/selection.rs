//! Pure terminal text selection model (linear, word, row, select-all).
//!
//! Rows are scroll-invariant: row `0` is the top line of the live screen and negative rows
//! are scrollback history, so a selection stays anchored to its text while the viewport
//! scrolls. Convert viewport coordinates with [`GridPos::from_viewport`].

use super::surface::{CellAttrs, TerminalSurfaceSnapshot};

/// A cell position in scroll-invariant grid coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GridPos {
    pub row: i64,
    pub col: u16,
}

impl GridPos {
    pub const fn new(row: i64, col: u16) -> Self {
        Self { row, col }
    }

    /// Maps a viewport cell of `snapshot` to a scroll-invariant position.
    pub fn from_viewport(snapshot: &TerminalSurfaceSnapshot, viewport_row: u16, col: u16) -> Self {
        Self {
            row: i64::from(viewport_row) - snapshot.scrollback_offset as i64,
            col,
        }
    }

    /// Maps this position back to a viewport row of `snapshot`, if visible.
    pub fn viewport_row(self, snapshot: &TerminalSurfaceSnapshot) -> Option<u16> {
        let row = self.row + snapshot.scrollback_offset as i64;
        if row >= 0 && row < i64::from(snapshot.rows) {
            Some(row as u16)
        } else {
            None
        }
    }
}

/// The current selection: an anchor and an inclusive head, in any order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    range: Option<(GridPos, GridPos)>,
}

fn is_word_char(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| c.is_alphanumeric() || "_-./\\~:@+%#?=&".contains(c))
}

fn is_blank(text: &str) -> bool {
    text.chars().all(char::is_whitespace)
}

impl Selection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.range.is_none()
    }

    pub fn clear(&mut self) {
        self.range = None;
    }

    /// Starts a linear selection at `pos` (mouse down).
    pub fn begin(&mut self, pos: GridPos) {
        self.range = Some((pos, pos));
    }

    /// Moves the head of a linear selection to `pos` (mouse drag); begins one if empty.
    pub fn extend(&mut self, pos: GridPos) {
        match &mut self.range {
            Some((_, head)) => *head = pos,
            None => self.begin(pos),
        }
    }

    /// Sets an explicit linear selection between two inclusive endpoints.
    pub fn set(&mut self, start: GridPos, end: GridPos) {
        self.range = Some((start, end));
    }

    /// Ordered inclusive `(start, end)` endpoints.
    pub fn bounds(&self) -> Option<(GridPos, GridPos)> {
        self.range
            .map(|(a, b)| if a <= b { (a, b) } else { (b, a) })
    }

    /// Double-click: selects the run of word (or same-class) cells around `pos`.
    pub fn select_word(&mut self, snapshot: &TerminalSurfaceSnapshot, pos: GridPos) {
        let Some(vrow) = pos.viewport_row(snapshot) else {
            self.begin(pos);
            return;
        };
        let cells = snapshot.row_cells(vrow);
        if cells.is_empty() {
            self.begin(pos);
            return;
        }
        let col = usize::from(pos.col).min(cells.len() - 1);
        // Step off a wide continuation onto its lead cell.
        let col = if col > 0 && cells[col].attrs.contains(CellAttrs::WIDE_CONTINUATION) {
            col - 1
        } else {
            col
        };
        let class = |i: usize| -> u8 {
            let cell = &cells[i];
            if cell.attrs.contains(CellAttrs::WIDE_CONTINUATION) {
                // Inherit the class of the lead cell.
                return if i > 0 && is_word_char(&cells[i - 1].text) {
                    1
                } else {
                    2
                };
            }
            if is_blank(&cell.text) {
                0
            } else if is_word_char(&cell.text) {
                1
            } else {
                2
            }
        };
        let target = class(col);
        let mut start = col;
        while start > 0 && class(start - 1) == target {
            start -= 1;
        }
        let mut end = col;
        while end + 1 < cells.len() && class(end + 1) == target {
            end += 1;
        }
        self.range = Some((
            GridPos::new(pos.row, start as u16),
            GridPos::new(pos.row, end as u16),
        ));
    }

    /// Triple-click: selects the whole of `row`.
    pub fn select_row(&mut self, row: i64) {
        self.range = Some((GridPos::new(row, 0), GridPos::new(row, u16::MAX)));
    }

    /// Selects every row of the snapshot's viewport.
    pub fn select_all(&mut self, snapshot: &TerminalSurfaceSnapshot) {
        if snapshot.rows == 0 {
            self.clear();
            return;
        }
        let top = GridPos::from_viewport(snapshot, 0, 0);
        let bottom = GridPos::from_viewport(snapshot, snapshot.rows - 1, u16::MAX);
        self.range = Some((top, bottom));
    }

    /// Whether the scroll-invariant cell `(row, col)` is inside the selection.
    pub fn contains(&self, row: i64, col: u16) -> bool {
        let Some((start, end)) = self.bounds() else {
            return false;
        };
        let pos = GridPos::new(row, col);
        pos >= start && pos <= end
    }

    /// Extracts the selected text visible in `snapshot`: per-row trailing padding is trimmed,
    /// wide continuations are skipped, and rows are joined with `\n`.
    pub fn extract_text(&self, snapshot: &TerminalSurfaceSnapshot) -> String {
        let Some((start, end)) = self.bounds() else {
            return String::new();
        };
        let mut lines = Vec::new();
        for vrow in 0..snapshot.rows {
            let row = GridPos::from_viewport(snapshot, vrow, 0).row;
            if row < start.row || row > end.row {
                continue;
            }
            let cells = snapshot.row_cells(vrow);
            let first = if row == start.row {
                usize::from(start.col)
            } else {
                0
            };
            let last = if row == end.row {
                usize::from(end.col).min(cells.len().saturating_sub(1))
            } else {
                cells.len().saturating_sub(1)
            };
            let mut line = String::new();
            if first <= last && first < cells.len() {
                for cell in &cells[first..=last] {
                    if cell.attrs.contains(CellAttrs::WIDE_CONTINUATION) {
                        continue;
                    }
                    if cell.text.is_empty() {
                        line.push(' ');
                    } else {
                        line.push_str(&cell.text);
                    }
                }
            }
            lines.push(line.trim_end().to_string());
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::surface::RenderCell;
    use crate::theme::TerminalTheme;

    fn snapshot(lines: &[&str], cols: u16) -> TerminalSurfaceSnapshot {
        let theme = TerminalTheme::atlas_dark();
        let mut snap = TerminalSurfaceSnapshot::blank(lines.len() as u16, cols, &theme);
        for (r, line) in lines.iter().enumerate() {
            for (c, ch) in line.chars().enumerate().take(usize::from(cols)) {
                snap.cells[r * usize::from(cols) + c] = RenderCell {
                    text: ch.to_string(),
                    ..RenderCell::blank(&theme)
                };
            }
        }
        snap
    }

    #[test]
    fn empty_selection_extracts_nothing() {
        let snap = snapshot(&["hello"], 10);
        let sel = Selection::new();
        assert!(sel.is_empty());
        assert_eq!(sel.extract_text(&snap), "");
        assert!(!sel.contains(0, 0));
    }

    #[test]
    fn linear_selection_within_and_across_rows() {
        let snap = snapshot(&["hello world", "second line", "third"], 12);
        let mut sel = Selection::new();
        sel.begin(GridPos::new(0, 6));
        sel.extend(GridPos::new(0, 10));
        assert_eq!(sel.extract_text(&snap), "world");

        sel.set(GridPos::new(0, 6), GridPos::new(2, 2));
        assert_eq!(sel.extract_text(&snap), "world\nsecond line\nthi");

        // Reversed drag normalizes.
        sel.begin(GridPos::new(1, 10));
        sel.extend(GridPos::new(1, 7));
        assert_eq!(sel.extract_text(&snap), "line");
        assert!(sel.contains(1, 7) && sel.contains(1, 10));
        assert!(!sel.contains(1, 6) && !sel.contains(1, 11) && !sel.contains(0, 8));
    }

    #[test]
    fn trailing_padding_is_trimmed_per_row() {
        let snap = snapshot(&["ab", "cd  x"], 8);
        let mut sel = Selection::new();
        sel.set(GridPos::new(0, 0), GridPos::new(1, 7));
        assert_eq!(sel.extract_text(&snap), "ab\ncd  x");
    }

    #[test]
    fn word_selection_expands_to_word_boundaries() {
        let snap = snapshot(&["run cargo-test now", "path C:\\src\\main.rs ok"], 24);
        let mut sel = Selection::new();
        sel.select_word(&snap, GridPos::new(0, 7));
        assert_eq!(sel.extract_text(&snap), "cargo-test");
        sel.select_word(&snap, GridPos::new(1, 8));
        assert_eq!(sel.extract_text(&snap), "C:\\src\\main.rs");
        sel.select_word(&snap, GridPos::new(0, 0));
        assert_eq!(sel.extract_text(&snap), "run");
    }

    #[test]
    fn row_selection_covers_full_row() {
        let snap = snapshot(&["first", "the middle row", "last"], 16);
        let mut sel = Selection::new();
        sel.select_row(1);
        assert_eq!(sel.extract_text(&snap), "the middle row");
        assert!(sel.contains(1, 0) && sel.contains(1, 15));
        assert!(!sel.contains(0, 4) && !sel.contains(2, 0));
    }

    #[test]
    fn select_all_and_clear() {
        let snap = snapshot(&["one", "", "three  "], 8);
        let mut sel = Selection::new();
        sel.select_all(&snap);
        assert_eq!(sel.extract_text(&snap), "one\n\nthree");
        sel.clear();
        assert!(sel.is_empty());
        assert_eq!(sel.extract_text(&snap), "");
    }

    #[test]
    fn rows_are_scroll_invariant() {
        let mut snap = snapshot(&["history", "live top"], 10);
        snap.scrollback_offset = 1;
        // Viewport row 0 shows the scrollback line -1.
        let pos = GridPos::from_viewport(&snap, 0, 0);
        assert_eq!(pos.row, -1);
        let mut sel = Selection::new();
        sel.select_row(-1);
        assert_eq!(sel.extract_text(&snap), "history");
        // Scrolled back to live, row -1 is off-screen.
        snap.scrollback_offset = 0;
        assert_eq!(GridPos::new(-1, 0).viewport_row(&snap), None);
        assert_eq!(sel.extract_text(&snap), "");
    }

    #[test]
    fn wide_continuation_cells_are_skipped() {
        let theme = TerminalTheme::atlas_dark();
        let mut snap = snapshot(&["a  b"], 4);
        snap.cells[1] = RenderCell {
            text: "\u{4E2D}".to_string(),
            attrs: CellAttrs::WIDE,
            ..RenderCell::blank(&theme)
        };
        snap.cells[2] = RenderCell {
            attrs: CellAttrs::WIDE_CONTINUATION,
            ..RenderCell::blank(&theme)
        };
        let mut sel = Selection::new();
        sel.select_row(0);
        assert_eq!(sel.extract_text(&snap), "a\u{4E2D}b");
    }
}
