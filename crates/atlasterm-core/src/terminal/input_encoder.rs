//! Pure Win32 virtual-key and mouse event to xterm VT byte sequence encoders.

use super::surface::MouseTrackingMode;

/// Win32 virtual-key codes used by [`encode_key_down`].
pub mod vk {
    pub const BACK: u16 = 0x08;
    pub const TAB: u16 = 0x09;
    pub const RETURN: u16 = 0x0D;
    pub const ESCAPE: u16 = 0x1B;
    pub const SPACE: u16 = 0x20;
    pub const PRIOR: u16 = 0x21;
    pub const NEXT: u16 = 0x22;
    pub const END: u16 = 0x23;
    pub const HOME: u16 = 0x24;
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
    pub const INSERT: u16 = 0x2D;
    pub const DELETE: u16 = 0x2E;
    pub const KEY_0: u16 = 0x30;
    pub const KEY_9: u16 = 0x39;
    pub const KEY_A: u16 = 0x41;
    pub const KEY_Z: u16 = 0x5A;
    pub const F1: u16 = 0x70;
    pub const F12: u16 = 0x7B;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct KeyModifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl KeyModifiers {
    pub const NONE: Self = Self {
        shift: false,
        ctrl: false,
        alt: false,
    };
    pub const SHIFT: Self = Self {
        shift: true,
        ctrl: false,
        alt: false,
    };
    pub const CTRL: Self = Self {
        shift: false,
        ctrl: true,
        alt: false,
    };
    pub const ALT: Self = Self {
        shift: false,
        ctrl: false,
        alt: true,
    };

    pub const fn new(shift: bool, ctrl: bool, alt: bool) -> Self {
        Self { shift, ctrl, alt }
    }

    pub const fn is_empty(self) -> bool {
        !self.shift && !self.ctrl && !self.alt
    }

    /// xterm modifier parameter: `1 + shift + 2*alt + 4*ctrl`.
    const fn xterm_param(self) -> u8 {
        1 + self.shift as u8 + 2 * self.alt as u8 + 4 * self.ctrl as u8
    }
}

/// `CSI 1;m <final>` with modifiers, otherwise `SS3 <final>` (app mode) or `CSI <final>`.
fn cursor_key(final_byte: u8, modifiers: KeyModifiers, ss3: bool) -> Vec<u8> {
    if modifiers.is_empty() {
        let intro = if ss3 { b'O' } else { b'[' };
        vec![0x1B, intro, final_byte]
    } else {
        let mut out = format!("\x1b[1;{}", modifiers.xterm_param()).into_bytes();
        out.push(final_byte);
        out
    }
}

/// `CSI n ~` or `CSI n;m ~` with modifiers.
fn tilde_key(code: u8, modifiers: KeyModifiers) -> Vec<u8> {
    if modifiers.is_empty() {
        format!("\x1b[{code}~").into_bytes()
    } else {
        format!("\x1b[{code};{}~", modifiers.xterm_param()).into_bytes()
    }
}

fn alt_prefixed(alt: bool, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 1);
    if alt {
        out.push(0x1B);
    }
    out.extend_from_slice(bytes);
    out
}

/// Encodes a `WM_KEYDOWN`/`WM_SYSKEYDOWN` virtual key as VT bytes.
///
/// Returns `None` for keys that should instead arrive as text through `WM_CHAR`
/// (unmodified or Shift-only printable keys) and for keys with no VT mapping.
pub fn encode_key_down(vk: u16, modifiers: KeyModifiers, app_cursor_mode: bool) -> Option<Vec<u8>> {
    let m = modifiers;
    let bytes = match vk {
        vk::UP => cursor_key(b'A', m, app_cursor_mode),
        vk::DOWN => cursor_key(b'B', m, app_cursor_mode),
        vk::RIGHT => cursor_key(b'C', m, app_cursor_mode),
        vk::LEFT => cursor_key(b'D', m, app_cursor_mode),
        vk::HOME => cursor_key(b'H', m, app_cursor_mode),
        vk::END => cursor_key(b'F', m, app_cursor_mode),
        vk::INSERT => tilde_key(2, m),
        vk::DELETE => tilde_key(3, m),
        vk::PRIOR => tilde_key(5, m),
        vk::NEXT => tilde_key(6, m),
        vk::F1..=vk::F12 => {
            let n = (vk - vk::F1) as usize;
            if n < 4 {
                // F1..F4 are SS3 P..S, CSI 1;m P..S with modifiers.
                cursor_key(b"PQRS"[n], m, true)
            } else {
                const CODES: [u8; 8] = [15, 17, 18, 19, 20, 21, 23, 24];
                tilde_key(CODES[n - 4], m)
            }
        }
        vk::TAB if m.shift => alt_prefixed(m.alt, b"\x1b[Z"),
        vk::TAB => alt_prefixed(m.alt, b"\t"),
        vk::BACK if m.ctrl => alt_prefixed(m.alt, b"\x08"),
        vk::BACK => alt_prefixed(m.alt, b"\x7f"),
        vk::RETURN => alt_prefixed(m.alt, b"\r"),
        vk::ESCAPE => alt_prefixed(m.alt, b"\x1b"),
        vk::SPACE if m.ctrl => alt_prefixed(m.alt, b"\x00"),
        vk::SPACE if m.alt => alt_prefixed(true, b" "),
        vk::KEY_A..=vk::KEY_Z if m.ctrl => alt_prefixed(m.alt, &[(vk - vk::KEY_A + 1) as u8]),
        vk::KEY_A..=vk::KEY_Z if m.alt => {
            let base = vk as u8;
            let ch = if m.shift {
                base
            } else {
                base.to_ascii_lowercase()
            };
            alt_prefixed(true, &[ch])
        }
        vk::KEY_0..=vk::KEY_9 if m.alt && !m.ctrl && !m.shift => alt_prefixed(true, &[vk as u8]),
        _ => return None,
    };
    Some(bytes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    /// Motion with no button held.
    None,
    WheelUp,
    WheelDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseEventKind {
    Press,
    Release,
    Motion,
}

/// A mouse event over the grid; `col`/`row` are 0-based viewport cell coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MouseEvent {
    pub kind: MouseEventKind,
    pub button: MouseButton,
    pub col: u16,
    pub row: u16,
    pub modifiers: KeyModifiers,
}

impl MouseButton {
    fn code(self) -> u16 {
        match self {
            Self::Left => 0,
            Self::Middle => 1,
            Self::Right => 2,
            Self::None => 3,
            Self::WheelUp => 64,
            Self::WheelDown => 65,
        }
    }

    fn is_wheel(self) -> bool {
        matches!(self, Self::WheelUp | Self::WheelDown)
    }
}

/// Encodes a mouse event for the active xterm tracking mode.
///
/// `sgr` selects `CSI < b;x;y M/m`; otherwise the legacy `CSI M bxy` form is used, which
/// cannot represent coordinates beyond 223 (returns `None`). Returns `None` when the mode
/// does not report this event.
pub fn encode_mouse_event(
    event: &MouseEvent,
    mode: MouseTrackingMode,
    sgr: bool,
) -> Option<Vec<u8>> {
    let reported = match (mode, event.kind) {
        (MouseTrackingMode::None, _) => false,
        (_, MouseEventKind::Press) => event.button != MouseButton::None,
        (MouseTrackingMode::X10, _) => false,
        (_, MouseEventKind::Release) => !event.button.is_wheel(),
        (MouseTrackingMode::Vt200, MouseEventKind::Motion) => false,
        (MouseTrackingMode::ButtonEvent, MouseEventKind::Motion) => {
            !matches!(event.button, MouseButton::None) && !event.button.is_wheel()
        }
        (MouseTrackingMode::AnyEvent, MouseEventKind::Motion) => !event.button.is_wheel(),
    };
    if !reported {
        return None;
    }

    let mut cb = event.button.code();
    if mode != MouseTrackingMode::X10 {
        let m = event.modifiers;
        cb += 4 * u16::from(m.shift) + 8 * u16::from(m.alt) + 16 * u16::from(m.ctrl);
    }
    if event.kind == MouseEventKind::Motion {
        cb += 32;
    }
    let x = u32::from(event.col) + 1;
    let y = u32::from(event.row) + 1;

    if sgr {
        let final_byte = if event.kind == MouseEventKind::Release {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{cb};{x};{y}{final_byte}").into_bytes());
    }

    if event.kind == MouseEventKind::Release {
        // Legacy encoding cannot name the released button.
        cb = (cb & !0b11) | 3;
    }
    let enc = |v: u32| -> Option<u8> { u8::try_from(v + 32).ok() };
    Some(vec![
        0x1B,
        b'[',
        b'M',
        enc(u32::from(cb))?,
        enc(x)?,
        enc(y)?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(vk: u16, m: KeyModifiers) -> Option<Vec<u8>> {
        encode_key_down(vk, m, false)
    }

    #[test]
    fn arrows_normal_vs_application_cursor_mode() {
        assert_eq!(
            encode_key_down(vk::UP, KeyModifiers::NONE, false).unwrap(),
            b"\x1b[A"
        );
        assert_eq!(
            encode_key_down(vk::DOWN, KeyModifiers::NONE, false).unwrap(),
            b"\x1b[B"
        );
        assert_eq!(
            encode_key_down(vk::RIGHT, KeyModifiers::NONE, false).unwrap(),
            b"\x1b[C"
        );
        assert_eq!(
            encode_key_down(vk::LEFT, KeyModifiers::NONE, false).unwrap(),
            b"\x1b[D"
        );
        assert_eq!(
            encode_key_down(vk::UP, KeyModifiers::NONE, true).unwrap(),
            b"\x1bOA"
        );
        assert_eq!(
            encode_key_down(vk::DOWN, KeyModifiers::NONE, true).unwrap(),
            b"\x1bOB"
        );
        assert_eq!(
            encode_key_down(vk::RIGHT, KeyModifiers::NONE, true).unwrap(),
            b"\x1bOC"
        );
        assert_eq!(
            encode_key_down(vk::LEFT, KeyModifiers::NONE, true).unwrap(),
            b"\x1bOD"
        );
        assert_eq!(
            encode_key_down(vk::HOME, KeyModifiers::NONE, false).unwrap(),
            b"\x1b[H"
        );
        assert_eq!(
            encode_key_down(vk::END, KeyModifiers::NONE, true).unwrap(),
            b"\x1bOF"
        );
        // Modified arrows use CSI 1;m regardless of cursor mode.
        assert_eq!(
            encode_key_down(vk::UP, KeyModifiers::CTRL, true).unwrap(),
            b"\x1b[1;5A"
        );
        assert_eq!(
            encode_key_down(vk::LEFT, KeyModifiers::SHIFT, false).unwrap(),
            b"\x1b[1;2D"
        );
        assert_eq!(
            encode_key_down(vk::RIGHT, KeyModifiers::ALT, false).unwrap(),
            b"\x1b[1;3C"
        );
    }

    #[test]
    fn editing_and_paging_keys() {
        assert_eq!(key(vk::INSERT, KeyModifiers::NONE).unwrap(), b"\x1b[2~");
        assert_eq!(key(vk::DELETE, KeyModifiers::NONE).unwrap(), b"\x1b[3~");
        assert_eq!(key(vk::PRIOR, KeyModifiers::NONE).unwrap(), b"\x1b[5~");
        assert_eq!(key(vk::NEXT, KeyModifiers::NONE).unwrap(), b"\x1b[6~");
        assert_eq!(key(vk::DELETE, KeyModifiers::CTRL).unwrap(), b"\x1b[3;5~");
    }

    #[test]
    fn function_keys_f1_to_f12() {
        let expected: [&[u8]; 12] = [
            b"\x1bOP",
            b"\x1bOQ",
            b"\x1bOR",
            b"\x1bOS",
            b"\x1b[15~",
            b"\x1b[17~",
            b"\x1b[18~",
            b"\x1b[19~",
            b"\x1b[20~",
            b"\x1b[21~",
            b"\x1b[23~",
            b"\x1b[24~",
        ];
        for (i, want) in expected.iter().enumerate() {
            assert_eq!(
                key(vk::F1 + i as u16, KeyModifiers::NONE).unwrap(),
                *want,
                "F{}",
                i + 1
            );
        }
        assert_eq!(key(vk::F1, KeyModifiers::SHIFT).unwrap(), b"\x1b[1;2P");
        assert_eq!(key(vk::F1 + 4, KeyModifiers::CTRL).unwrap(), b"\x1b[15;5~");
    }

    #[test]
    fn tab_shift_tab_enter_escape_backspace() {
        assert_eq!(key(vk::TAB, KeyModifiers::NONE).unwrap(), b"\t");
        assert_eq!(key(vk::TAB, KeyModifiers::SHIFT).unwrap(), b"\x1b[Z");
        assert_eq!(key(vk::RETURN, KeyModifiers::NONE).unwrap(), b"\r");
        assert_eq!(key(vk::ESCAPE, KeyModifiers::NONE).unwrap(), b"\x1b");
        assert_eq!(key(vk::BACK, KeyModifiers::NONE).unwrap(), b"\x7f");
        assert_eq!(key(vk::BACK, KeyModifiers::CTRL).unwrap(), b"\x08");
    }

    #[test]
    fn ctrl_letters_and_ctrl_space() {
        for (i, vk_code) in (vk::KEY_A..=vk::KEY_Z).enumerate() {
            assert_eq!(key(vk_code, KeyModifiers::CTRL).unwrap(), vec![i as u8 + 1]);
        }
        assert_eq!(key(vk::KEY_A + 2, KeyModifiers::CTRL).unwrap(), b"\x03");
        assert_eq!(key(vk::SPACE, KeyModifiers::CTRL).unwrap(), b"\x00");
    }

    #[test]
    fn alt_prefixes_escape() {
        assert_eq!(key(vk::KEY_A + 1, KeyModifiers::ALT).unwrap(), b"\x1bb");
        assert_eq!(
            key(vk::KEY_A + 1, KeyModifiers::new(true, false, true)).unwrap(),
            b"\x1bB"
        );
        assert_eq!(key(vk::KEY_0 + 5, KeyModifiers::ALT).unwrap(), b"\x1b5");
        assert_eq!(
            key(vk::KEY_A + 23, KeyModifiers::new(false, true, true)).unwrap(),
            b"\x1b\x18"
        );
        assert_eq!(key(vk::RETURN, KeyModifiers::ALT).unwrap(), b"\x1b\r");
        assert_eq!(key(vk::BACK, KeyModifiers::ALT).unwrap(), b"\x1b\x7f");
        assert_eq!(key(vk::ESCAPE, KeyModifiers::ALT).unwrap(), b"\x1b\x1b");
        assert_eq!(key(vk::SPACE, KeyModifiers::ALT).unwrap(), b"\x1b ");
    }

    #[test]
    fn plain_printable_keys_defer_to_wm_char() {
        assert_eq!(key(vk::KEY_A, KeyModifiers::NONE), None);
        assert_eq!(key(vk::KEY_A, KeyModifiers::SHIFT), None);
        assert_eq!(key(vk::KEY_0, KeyModifiers::NONE), None);
        assert_eq!(key(vk::SPACE, KeyModifiers::NONE), None);
        assert_eq!(key(0x10, KeyModifiers::NONE), None); // VK_SHIFT itself
    }

    fn ev(kind: MouseEventKind, button: MouseButton, col: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            button,
            col,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    use MouseEventKind::{Motion, Press, Release};

    #[test]
    fn mouse_none_mode_reports_nothing() {
        for sgr in [false, true] {
            assert_eq!(
                encode_mouse_event(
                    &ev(Press, MouseButton::Left, 0, 0),
                    MouseTrackingMode::None,
                    sgr
                ),
                None
            );
        }
    }

    #[test]
    fn mouse_x10_reports_presses_only_without_modifiers() {
        let mode = MouseTrackingMode::X10;
        let mut press = ev(Press, MouseButton::Left, 4, 9);
        press.modifiers = KeyModifiers::CTRL;
        assert_eq!(
            encode_mouse_event(&press, mode, false).unwrap(),
            b"\x1b[M\x20\x25\x2a"
        );
        assert_eq!(
            encode_mouse_event(&press, mode, true).unwrap(),
            b"\x1b[<0;5;10M"
        );
        assert_eq!(
            encode_mouse_event(&ev(Release, MouseButton::Left, 4, 9), mode, false),
            None
        );
        assert_eq!(
            encode_mouse_event(&ev(Motion, MouseButton::Left, 4, 9), mode, true),
            None
        );
    }

    #[test]
    fn mouse_vt200_reports_press_release_and_wheel() {
        let mode = MouseTrackingMode::Vt200;
        let right = ev(Press, MouseButton::Right, 0, 0);
        assert_eq!(
            encode_mouse_event(&right, mode, false).unwrap(),
            b"\x1b[M\x22\x21\x21"
        );
        assert_eq!(
            encode_mouse_event(&right, mode, true).unwrap(),
            b"\x1b[<2;1;1M"
        );
        let rel = ev(Release, MouseButton::Right, 0, 0);
        assert_eq!(
            encode_mouse_event(&rel, mode, false).unwrap(),
            b"\x1b[M\x23\x21\x21"
        );
        assert_eq!(
            encode_mouse_event(&rel, mode, true).unwrap(),
            b"\x1b[<2;1;1m"
        );
        let mut shift_mid = ev(Press, MouseButton::Middle, 1, 1);
        shift_mid.modifiers = KeyModifiers::new(true, true, true);
        assert_eq!(
            encode_mouse_event(&shift_mid, mode, true).unwrap(),
            b"\x1b[<29;2;2M"
        );
        assert_eq!(
            encode_mouse_event(&ev(Press, MouseButton::WheelUp, 2, 3), mode, true).unwrap(),
            b"\x1b[<64;3;4M"
        );
        assert_eq!(
            encode_mouse_event(&ev(Press, MouseButton::WheelDown, 2, 3), mode, false).unwrap(),
            b"\x1b[M\x61\x23\x24"
        );
        assert_eq!(
            encode_mouse_event(&ev(Release, MouseButton::WheelDown, 2, 3), mode, true),
            None
        );
        assert_eq!(
            encode_mouse_event(&ev(Motion, MouseButton::Left, 2, 3), mode, true),
            None
        );
    }

    #[test]
    fn mouse_button_event_reports_drag_motion_only() {
        let mode = MouseTrackingMode::ButtonEvent;
        let drag = ev(Motion, MouseButton::Left, 9, 4);
        assert_eq!(
            encode_mouse_event(&drag, mode, true).unwrap(),
            b"\x1b[<32;10;5M"
        );
        assert_eq!(
            encode_mouse_event(&drag, mode, false).unwrap(),
            b"\x1b[M\x40\x2a\x25"
        );
        assert_eq!(
            encode_mouse_event(&ev(Motion, MouseButton::None, 9, 4), mode, true),
            None
        );
        assert_eq!(
            encode_mouse_event(&ev(Press, MouseButton::Left, 9, 4), mode, true).unwrap(),
            b"\x1b[<0;10;5M"
        );
        assert_eq!(
            encode_mouse_event(&ev(Release, MouseButton::Left, 9, 4), mode, true).unwrap(),
            b"\x1b[<0;10;5m"
        );
    }

    #[test]
    fn mouse_any_event_reports_hover_motion() {
        let mode = MouseTrackingMode::AnyEvent;
        let hover = ev(Motion, MouseButton::None, 0, 1);
        assert_eq!(
            encode_mouse_event(&hover, mode, true).unwrap(),
            b"\x1b[<35;1;2M"
        );
        assert_eq!(
            encode_mouse_event(&hover, mode, false).unwrap(),
            b"\x1b[M\x43\x21\x22"
        );
        let drag = ev(Motion, MouseButton::Right, 0, 1);
        assert_eq!(
            encode_mouse_event(&drag, mode, true).unwrap(),
            b"\x1b[<34;1;2M"
        );
        assert_eq!(
            encode_mouse_event(&ev(Release, MouseButton::Left, 0, 1), mode, false).unwrap(),
            b"\x1b[M\x23\x21\x22"
        );
    }

    #[test]
    fn legacy_encoding_rejects_out_of_range_coordinates_sgr_does_not() {
        let far = ev(Press, MouseButton::Left, 300, 0);
        assert_eq!(
            encode_mouse_event(&far, MouseTrackingMode::Vt200, false),
            None
        );
        assert_eq!(
            encode_mouse_event(&far, MouseTrackingMode::Vt200, true).unwrap(),
            b"\x1b[<0;301;1M"
        );
        let edge = ev(Press, MouseButton::Left, 222, 0);
        assert_eq!(
            encode_mouse_event(&edge, MouseTrackingMode::Vt200, false).unwrap(),
            vec![0x1B, b'[', b'M', 32, 255, 33]
        );
    }
}
