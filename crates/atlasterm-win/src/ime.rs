//! IMM32 input-method support for terminal panes.
//!
//! * `WM_IME_STARTCOMPOSITION` / `WM_IME_COMPOSITION` move the IME composition and candidate
//!   popup to the focused pane's text cursor (`ImmSetCompositionWindow(CFS_POINT)`).
//! * A `GCS_RESULTSTR` commit is read as UTF-16, converted to UTF-8 and handed back to the
//!   window so the shell writes it to the focused ConPTY pane in one piece (instead of a
//!   stream of `WM_IME_CHAR`s).
//!
//! The UTF-16 conversion and the cell-to-pixel mapping are pure and unit-tested.

/// Converts UTF-16 code units (surrogate pairs included) to UTF-8. Lone surrogates become
/// U+FFFD instead of panicking or truncating the string.
pub fn utf16_to_utf8(units: &[u16]) -> String {
    char::decode_utf16(units.iter().copied())
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Maps a pane's text cursor to the IME anchor point in client pixels.
///
/// `origin_dip` is the top-left of the pane's terminal grid in client DIPs, `cell_dip` the cell
/// size in DIPs, `cursor` the `(row, col)` of the cursor, and `dpi` the window DPI. The point is
/// the top-left of the cursor cell, which is what `CFS_POINT` expects; the IME draws its
/// candidate list just below it.
pub fn cursor_to_point(
    origin_dip: (f32, f32),
    cell_dip: (f32, f32),
    cursor: (usize, usize),
    dpi: u32,
) -> (i32, i32) {
    let scale = dpi.max(1) as f32 / 96.0;
    let x = origin_dip.0 + cursor.1 as f32 * cell_dip.0;
    let y = origin_dip.1 + cursor.0 as f32 * cell_dip.1;
    ((x * scale).round() as i32, (y * scale).round() as i32)
}

/// Where a pane's text cursor sits: the grid origin and cell size in client DIPs plus the
/// cursor `(row, col)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImeCaret {
    pub origin_dip: (f32, f32),
    pub cell_dip: (f32, f32),
    pub cursor: (usize, usize),
}

impl ImeCaret {
    /// The IME anchor in client pixels at `dpi`.
    pub fn to_pixels(&self, dpi: u32) -> (i32, i32) {
        cursor_to_point(self.origin_dip, self.cell_dip, self.cursor, dpi)
    }
}

#[cfg(windows)]
pub use win::{commit_text, set_composition_point, ImeMessage};

#[cfg(windows)]
mod win {
    use super::utf16_to_utf8;
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
    use windows::Win32::UI::Input::Ime::{
        ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCompositionWindow,
        CFS_POINT, COMPOSITIONFORM, GCS_RESULTSTR,
    };
    use windows::Win32::UI::WindowsAndMessaging::{WM_IME_COMPOSITION, WM_IME_STARTCOMPOSITION};

    /// The IME messages this module handles.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ImeMessage {
        StartComposition,
        Composition,
    }

    impl ImeMessage {
        pub fn from_msg(msg: u32) -> Option<Self> {
            match msg {
                WM_IME_STARTCOMPOSITION => Some(Self::StartComposition),
                WM_IME_COMPOSITION => Some(Self::Composition),
                _ => None,
            }
        }
    }

    /// Places the composition / candidate window at `point` (client pixels).
    pub fn set_composition_point(hwnd: HWND, point: (i32, i32)) {
        unsafe {
            let himc = ImmGetContext(hwnd);
            if himc.is_invalid() {
                return;
            }
            let form = COMPOSITIONFORM {
                dwStyle: CFS_POINT,
                ptCurrentPos: POINT {
                    x: point.0,
                    y: point.1,
                },
                rcArea: RECT::default(),
            };
            let _ = ImmSetCompositionWindow(himc, &form);
            let _ = ImmReleaseContext(hwnd, himc);
        }
    }

    /// Reads the committed `GCS_RESULTSTR` text of a `WM_IME_COMPOSITION`, if it carries one.
    pub fn commit_text(hwnd: HWND, lparam: LPARAM) -> Option<String> {
        if (lparam.0 as u32) & GCS_RESULTSTR.0 == 0 {
            return None;
        }
        unsafe {
            let himc = ImmGetContext(hwnd);
            if himc.is_invalid() {
                return None;
            }
            let bytes = ImmGetCompositionStringW(himc, GCS_RESULTSTR, None, 0);
            let text = if bytes > 0 {
                let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
                let read = ImmGetCompositionStringW(
                    himc,
                    GCS_RESULTSTR,
                    Some(buf.as_mut_ptr().cast()),
                    (buf.len() * 2) as u32,
                );
                (read > 0).then(|| utf16_to_utf8(&buf[..read as usize / 2]))
            } else {
                None
            };
            let _ = ImmReleaseContext(hwnd, himc);
            text.filter(|t| !t.is_empty())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surrogate_pair_converts_to_four_utf8_bytes() {
        // U+1F600 GRINNING FACE = D83D DE00.
        let s = utf16_to_utf8(&[0x0061, 0xD83D, 0xDE00, 0x0062]);
        assert_eq!(s.as_bytes(), &[0x61, 0xF0, 0x9F, 0x98, 0x80, 0x62]);
    }

    #[test]
    fn cjk_text_round_trips() {
        let text = "\u{4F60}\u{597D}\u{3001}\u{65E5}\u{672C}\u{8A9E}";
        let units: Vec<u16> = text.encode_utf16().collect();
        assert_eq!(utf16_to_utf8(&units), text);
    }

    #[test]
    fn lone_surrogates_become_replacement_chars() {
        assert_eq!(utf16_to_utf8(&[0xD83D]), "\u{FFFD}");
        assert_eq!(utf16_to_utf8(&[0xDE00, 0x0041]), "\u{FFFD}A");
        assert_eq!(utf16_to_utf8(&[0x0041, 0xD800, 0xD800]), "A\u{FFFD}\u{FFFD}");
        assert_eq!(utf16_to_utf8(&[]), "");
    }

    #[test]
    fn cursor_maps_to_scaled_cell_origin() {
        assert_eq!(cursor_to_point((10.0, 20.0), (8.0, 16.0), (0, 0), 96), (10, 20));
        assert_eq!(cursor_to_point((10.0, 20.0), (8.0, 16.0), (2, 5), 96), (50, 52));
        // 150% scaling.
        assert_eq!(cursor_to_point((10.0, 20.0), (8.0, 16.0), (2, 5), 144), (75, 78));
        // A zero DPI never divides by zero.
        assert_eq!(cursor_to_point((0.0, 0.0), (8.0, 16.0), (1, 1), 0), (0, 0));
    }
}
