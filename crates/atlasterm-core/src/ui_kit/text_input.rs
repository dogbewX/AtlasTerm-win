//! Pure single-/multi-line editable text model.
//!
//! Positions are byte offsets into the UTF-8 text, always on char
//! boundaries. Clipboard and text measurement are injected so the model runs
//! headlessly; the Win32 host supplies the OS clipboard and DirectWrite
//! measurement.

use std::ops::Range;

use super::geometry::Point;

const MAX_UNDO: usize = 200;

/// Clipboard access injected by the host.
pub trait Clipboard {
    fn get_text(&mut self) -> Option<String>;
    fn set_text(&mut self, text: &str);
}

/// In-memory clipboard for tests and headless use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryClipboard {
    pub text: Option<String>,
}

impl Clipboard for MemoryClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.text.clone()
    }

    fn set_text(&mut self, text: &str) {
        self.text = Some(text.to_string());
    }
}

/// Text measurement injected by the host (DirectWrite in the app).
pub trait TextMeasure {
    /// Advance width of `text` laid out on one line.
    fn width(&self, text: &str) -> f32;
    fn line_height(&self) -> f32;
}

/// Fixed-advance measurement: every char is `char_width` wide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonospaceMeasure {
    pub char_width: f32,
    pub line_height: f32,
}

impl TextMeasure for MonospaceMeasure {
    fn width(&self, text: &str) -> f32 {
        text.chars().count() as f32 * self.char_width
    }

    fn line_height(&self) -> f32 {
        self.line_height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl KeyModifiers {
    pub const NONE: Self = Self {
        ctrl: false,
        shift: false,
        alt: false,
    };
    pub const CTRL: Self = Self {
        ctrl: true,
        shift: false,
        alt: false,
    };
    pub const SHIFT: Self = Self {
        ctrl: false,
        shift: true,
        alt: false,
    };
    pub const CTRL_SHIFT: Self = Self {
        ctrl: true,
        shift: true,
        alt: false,
    };
}

/// Keys the editor understands. Printable input arrives as `Char`
/// (`WM_CHAR`); Ctrl chords arrive as `Char` with `ctrl` set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKey {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Backspace,
    Delete,
    Enter,
    Escape,
    Tab,
    Char(char),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextInputOutcome {
    /// Not consumed; the host may route the key elsewhere.
    Ignored,
    /// Consumed without changing the text (caret move, selection, copy).
    Handled,
    /// Text changed.
    Edited,
    /// Enter (single-line) or Ctrl+Enter (multi-line): submit this text.
    Commit(String),
    /// Escape: discard edits.
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    text: String,
    caret: usize,
    anchor: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Space,
    Word,
    Punct,
}

fn class_of(c: char) -> CharClass {
    if c.is_whitespace() {
        CharClass::Space
    } else if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextInputState {
    text: String,
    caret: usize,
    anchor: Option<usize>,
    multiline: bool,
    undo: Vec<Snapshot>,
    typing_run: bool,
    preferred_col: Option<usize>,
    dragging: bool,
    scroll: Point,
}

impl TextInputState {
    pub fn single_line(text: &str) -> Self {
        Self::new(text, false)
    }

    pub fn multi_line(text: &str) -> Self {
        Self::new(text, true)
    }

    pub fn new(text: &str, multiline: bool) -> Self {
        let text = if multiline {
            text.to_string()
        } else {
            sanitize_single_line(text)
        };
        Self {
            caret: text.len(),
            text,
            anchor: None,
            multiline,
            undo: Vec::new(),
            typing_run: false,
            preferred_col: None,
            dragging: false,
            scroll: Point::default(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_multiline(&self) -> bool {
        self.multiline
    }

    /// Replace the text (not undoable); caret moves to the end.
    pub fn set_text(&mut self, text: &str) {
        self.text = if self.multiline {
            text.to_string()
        } else {
            sanitize_single_line(text)
        };
        self.caret = self.text.len();
        self.anchor = None;
        self.undo.clear();
        self.reset_transient();
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Ordered, non-empty selection range.
    pub fn selection(&self) -> Option<Range<usize>> {
        let a = self.anchor?;
        (a != self.caret).then(|| a.min(self.caret)..a.max(self.caret))
    }

    pub fn has_selection(&self) -> bool {
        self.selection().is_some()
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selection().map(|r| &self.text[r])
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Place the caret at `pos` (snapped to a char boundary), optionally
    /// extending the selection.
    pub fn set_caret(&mut self, pos: usize, extend: bool) {
        let pos = self.snap(pos);
        if extend {
            self.anchor.get_or_insert(self.caret);
        } else {
            self.anchor = None;
        }
        self.caret = pos;
        self.typing_run = false;
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.caret = self.text.len();
        self.typing_run = false;
    }

    /// Insert `s` replacing the selection. Newlines become spaces in
    /// single-line mode.
    pub fn insert_str(&mut self, s: &str) {
        let s = if self.multiline {
            s.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            sanitize_single_line(s)
        };
        self.push_undo();
        self.typing_run = false;
        self.replace_selection(&s);
    }

    /// Insert one typed character. Consecutive typing within a word is
    /// undone as one step.
    pub fn insert_char(&mut self, c: char) {
        let c = if !self.multiline && (c == '\n' || c == '\r') {
            ' '
        } else {
            c
        };
        if !self.typing_run || self.has_selection() || c.is_whitespace() {
            self.push_undo();
        }
        let mut buf = [0u8; 4];
        self.replace_selection(c.encode_utf8(&mut buf));
        self.typing_run = !c.is_whitespace();
    }

    pub fn delete_backward(&mut self, word: bool) -> bool {
        if self.has_selection() {
            self.push_undo();
            self.replace_selection("");
            return true;
        }
        let start = if word {
            self.word_left(self.caret)
        } else {
            self.prev_boundary(self.caret)
        };
        self.delete_range(start..self.caret)
    }

    pub fn delete_forward(&mut self, word: bool) -> bool {
        if self.has_selection() {
            self.push_undo();
            self.replace_selection("");
            return true;
        }
        let end = if word {
            self.word_right(self.caret)
        } else {
            self.next_boundary(self.caret)
        };
        self.delete_range(self.caret..end)
    }

    /// Copy the selection; returns whether anything was copied.
    pub fn copy(&self, clipboard: &mut dyn Clipboard) -> bool {
        match self.selected_text() {
            Some(t) => {
                clipboard.set_text(t);
                true
            }
            None => false,
        }
    }

    pub fn cut(&mut self, clipboard: &mut dyn Clipboard) -> bool {
        if !self.copy(clipboard) {
            return false;
        }
        self.push_undo();
        self.replace_selection("");
        true
    }

    pub fn paste(&mut self, clipboard: &mut dyn Clipboard) -> bool {
        match clipboard.get_text() {
            Some(t) if !t.is_empty() => {
                self.insert_str(&t);
                true
            }
            _ => false,
        }
    }

    /// Restore the state before the last edit.
    pub fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some(snap) => {
                self.text = snap.text;
                self.caret = snap.caret;
                self.anchor = snap.anchor;
                self.reset_transient();
                true
            }
            None => false,
        }
    }

    pub fn handle_key(
        &mut self,
        key: TextKey,
        mods: KeyModifiers,
        clipboard: &mut dyn Clipboard,
    ) -> TextInputOutcome {
        use TextInputOutcome::{Cancel, Commit, Edited, Handled, Ignored};
        let edited = |changed: bool| if changed { Edited } else { Handled };
        if !matches!(key, TextKey::Up | TextKey::Down) {
            self.preferred_col = None;
        }
        match key {
            TextKey::Left | TextKey::Right => {
                let left = key == TextKey::Left;
                let target = match (self.selection(), mods.shift, mods.ctrl) {
                    (Some(sel), false, false) => {
                        if left {
                            sel.start
                        } else {
                            sel.end
                        }
                    }
                    (_, _, true) if left => self.word_left(self.caret),
                    (_, _, true) => self.word_right(self.caret),
                    _ if left => self.prev_boundary(self.caret),
                    _ => self.next_boundary(self.caret),
                };
                self.set_caret(target, mods.shift);
                Handled
            }
            TextKey::Up | TextKey::Down => {
                let target = self.vertical_target(key == TextKey::Down);
                let col = self.preferred_col;
                self.set_caret(target, mods.shift);
                self.preferred_col = col;
                Handled
            }
            TextKey::Home => {
                let target = if mods.ctrl {
                    0
                } else {
                    self.line_range_at(self.caret).start
                };
                self.set_caret(target, mods.shift);
                Handled
            }
            TextKey::End => {
                let target = if mods.ctrl {
                    self.text.len()
                } else {
                    self.line_range_at(self.caret).end
                };
                self.set_caret(target, mods.shift);
                Handled
            }
            TextKey::Backspace => edited(self.delete_backward(mods.ctrl)),
            TextKey::Delete => edited(self.delete_forward(mods.ctrl)),
            TextKey::Enter => {
                if self.multiline && !mods.ctrl {
                    self.insert_str("\n");
                    Edited
                } else {
                    Commit(self.text.clone())
                }
            }
            TextKey::Escape => Cancel,
            TextKey::Tab => Ignored,
            TextKey::Char(c) if mods.ctrl => match c.to_ascii_lowercase() {
                'a' => {
                    self.select_all();
                    Handled
                }
                'c' => {
                    self.copy(clipboard);
                    Handled
                }
                'x' => edited(self.cut(clipboard)),
                'v' => edited(self.paste(clipboard)),
                'z' => edited(self.undo()),
                _ => Ignored,
            },
            TextKey::Char(c) if c.is_control() => Ignored,
            TextKey::Char(c) => {
                self.insert_char(c);
                Edited
            }
        }
    }

    // ----- mouse & layout ------------------------------------------------

    /// Byte position closest to `p`, given in viewport coordinates (the
    /// scroll offset is added here).
    pub fn position_at(&self, p: Point, measure: &dyn TextMeasure) -> usize {
        let cx = p.x + self.scroll.x;
        let cy = p.y + self.scroll.y;
        let lines = self.line_ranges();
        let idx = if self.multiline && measure.line_height() > 0.0 {
            ((cy / measure.line_height()).floor().max(0.0) as usize).min(lines.len() - 1)
        } else {
            0
        };
        let range = lines[idx].clone();
        let line = &self.text[range.clone()];
        let mut prev_w = 0.0;
        for (i, ch) in line.char_indices() {
            let w = measure.width(&line[..i + ch.len_utf8()]);
            if cx < (prev_w + w) / 2.0 {
                return range.start + i;
            }
            prev_w = w;
        }
        range.end
    }

    /// Mouse button down: place the caret (Shift extends the selection) and
    /// begin a drag selection.
    pub fn mouse_down(&mut self, p: Point, shift: bool, measure: &dyn TextMeasure) {
        let pos = self.position_at(p, measure);
        self.preferred_col = None;
        if shift {
            self.set_caret(pos, true);
        } else {
            self.caret = pos;
            self.anchor = Some(pos);
            self.typing_run = false;
        }
        self.dragging = true;
    }

    /// Mouse moved with the button held: extend the selection.
    pub fn mouse_drag(&mut self, p: Point, measure: &dyn TextMeasure) -> bool {
        if !self.dragging {
            return false;
        }
        let pos = self.position_at(p, measure);
        self.anchor.get_or_insert(self.caret);
        let changed = pos != self.caret;
        self.caret = pos;
        changed
    }

    pub fn mouse_up(&mut self) {
        self.dragging = false;
    }

    /// Caret top-left in content coordinates (before scrolling).
    pub fn caret_point(&self, measure: &dyn TextMeasure) -> Point {
        let lines = self.line_ranges();
        let idx = self.line_index_at(self.caret, &lines);
        let start = lines[idx].start;
        Point::new(
            measure.width(&self.text[start..self.caret]),
            idx as f32 * measure.line_height(),
        )
    }

    /// Full content size `(width, height)`.
    pub fn content_size(&self, measure: &dyn TextMeasure) -> (f32, f32) {
        let lines = self.line_ranges();
        let w = lines
            .iter()
            .map(|r| measure.width(&self.text[r.clone()]))
            .fold(0.0, f32::max);
        (w, lines.len() as f32 * measure.line_height())
    }

    pub fn scroll_offset(&self) -> Point {
        self.scroll
    }

    pub fn set_scroll_offset(&mut self, offset: Point) {
        self.scroll = Point::new(offset.x.max(0.0), offset.y.max(0.0));
    }

    /// Scroll minimally so the caret is inside a `width` x `height`
    /// viewport; also pulls the offset back when content shrinks.
    pub fn ensure_caret_visible(&mut self, width: f32, height: f32, measure: &dyn TextMeasure) {
        const CARET_W: f32 = 1.0;
        let caret = self.caret_point(measure);
        let lh = measure.line_height();
        let (content_w, content_h) = self.content_size(measure);
        let mut s = self.scroll;
        if caret.x < s.x {
            s.x = caret.x;
        } else if caret.x + CARET_W > s.x + width {
            s.x = caret.x + CARET_W - width;
        }
        s.x = s.x.clamp(0.0, (content_w + CARET_W - width).max(0.0));
        if self.multiline {
            if caret.y < s.y {
                s.y = caret.y;
            } else if caret.y + lh > s.y + height {
                s.y = caret.y + lh - height;
            }
            s.y = s.y.clamp(0.0, (content_h - height).max(0.0));
        } else {
            s.y = 0.0;
        }
        self.scroll = s;
    }

    // ----- internals -----------------------------------------------------

    fn reset_transient(&mut self) {
        self.typing_run = false;
        self.preferred_col = None;
        self.dragging = false;
    }

    fn snap(&self, pos: usize) -> usize {
        let mut pos = pos.min(self.text.len());
        while !self.text.is_char_boundary(pos) {
            pos -= 1;
        }
        pos
    }

    fn push_undo(&mut self) {
        self.undo.push(Snapshot {
            text: self.text.clone(),
            caret: self.caret,
            anchor: self.anchor,
        });
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
    }

    fn replace_selection(&mut self, s: &str) {
        let range = self.selection().unwrap_or(self.caret..self.caret);
        self.text.replace_range(range.clone(), s);
        self.caret = range.start + s.len();
        self.anchor = None;
    }

    fn delete_range(&mut self, range: Range<usize>) -> bool {
        if range.is_empty() {
            return false;
        }
        self.push_undo();
        self.typing_run = false;
        self.text.replace_range(range.clone(), "");
        self.caret = range.start;
        self.anchor = None;
        true
    }

    fn prev_boundary(&self, pos: usize) -> usize {
        self.text[..pos]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self, pos: usize) -> usize {
        pos + self.text[pos..].chars().next().map_or(0, char::len_utf8)
    }

    /// Ctrl+Right: skip the current run of word/punct chars, then whitespace.
    fn word_right(&self, pos: usize) -> usize {
        let mut chars = self.text[pos..].char_indices().peekable();
        let Some(&(_, first)) = chars.peek() else {
            return pos;
        };
        let first = class_of(first);
        let mut end = pos;
        if first != CharClass::Space {
            while let Some(&(i, c)) = chars.peek() {
                if class_of(c) != first {
                    break;
                }
                end = pos + i + c.len_utf8();
                chars.next();
            }
        }
        while let Some(&(i, c)) = chars.peek() {
            if class_of(c) != CharClass::Space {
                break;
            }
            end = pos + i + c.len_utf8();
            chars.next();
        }
        end
    }

    /// Ctrl+Left: skip whitespace backwards, then the preceding run.
    fn word_left(&self, pos: usize) -> usize {
        let mut chars = self.text[..pos].char_indices().rev().peekable();
        let mut start = pos;
        while let Some(&(i, c)) = chars.peek() {
            if class_of(c) != CharClass::Space {
                break;
            }
            start = i;
            chars.next();
        }
        let Some(&(_, c)) = chars.peek() else {
            return start;
        };
        let cls = class_of(c);
        while let Some(&(i, c)) = chars.peek() {
            if class_of(c) != cls {
                break;
            }
            start = i;
            chars.next();
        }
        start
    }

    fn line_ranges(&self) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        let mut start = 0;
        for (i, c) in self.text.char_indices() {
            if c == '\n' {
                out.push(start..i);
                start = i + 1;
            }
        }
        out.push(start..self.text.len());
        out
    }

    fn line_index_at(&self, pos: usize, lines: &[Range<usize>]) -> usize {
        lines
            .iter()
            .position(|r| pos <= r.end)
            .unwrap_or(lines.len() - 1)
    }

    fn line_range_at(&self, pos: usize) -> Range<usize> {
        let lines = self.line_ranges();
        let idx = self.line_index_at(pos, &lines);
        lines[idx].clone()
    }

    fn vertical_target(&mut self, down: bool) -> usize {
        let lines = self.line_ranges();
        let idx = self.line_index_at(self.caret, &lines);
        let col = self
            .preferred_col
            .unwrap_or_else(|| self.text[lines[idx].start..self.caret].chars().count());
        self.preferred_col = Some(col);
        // Past the first/last line: jump to the document edge and forget the
        // preferred column.
        let target = if down {
            if idx + 1 >= lines.len() {
                self.preferred_col = None;
                return self.text.len();
            }
            idx + 1
        } else {
            if idx == 0 {
                self.preferred_col = None;
                return 0;
            }
            idx - 1
        };
        let range = lines[target].clone();
        self.text[range.clone()]
            .char_indices()
            .nth(col)
            .map_or(range.end, |(i, _)| range.start + i)
    }
}

fn sanitize_single_line(s: &str) -> String {
    s.replace("\r\n", " ").replace(['\r', '\n'], " ")
}
