//! Symbolic key chord to terminal byte encoding.

use super::wire::ApiError;

/// Encodes a chord such as `enter`, `ctrl+c` or `alt+x` into PTY bytes.
pub fn encode_key(chord: &str) -> Result<Vec<u8>, ApiError> {
    let key = chord.trim().to_lowercase();
    let named: Option<&[u8]> = match key.as_str() {
        "enter" | "return" => Some(b"\r"),
        "esc" | "escape" => Some(b"\x1b"),
        "tab" => Some(b"\t"),
        "shift+tab" => Some(b"\x1b[Z"),
        "backspace" => Some(b"\x7f"),
        "delete" | "del" => Some(b"\x1b[3~"),
        "up" => Some(b"\x1b[A"),
        "down" => Some(b"\x1b[B"),
        "right" => Some(b"\x1b[C"),
        "left" => Some(b"\x1b[D"),
        "home" => Some(b"\x1b[H"),
        "end" => Some(b"\x1b[F"),
        "pageup" | "page_up" => Some(b"\x1b[5~"),
        "pagedown" | "page_down" => Some(b"\x1b[6~"),
        "space" => Some(b" "),
        _ => None,
    };
    if let Some(b) = named {
        return Ok(b.to_vec());
    }
    for sep in ["ctrl+", "ctrl-"] {
        if let Some(rest) = key.strip_prefix(sep) {
            if let [c @ b'a'..=b'z'] = rest.as_bytes() {
                return Ok(vec![c - b'a' + 1]);
            }
        }
    }
    if let Some(rest) = key.strip_prefix("alt+") {
        let mut chars = rest.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            let mut out = vec![0x1b];
            out.extend_from_slice(c.to_string().as_bytes());
            return Ok(out);
        }
        if let Ok(mut inner) = encode_key(rest) {
            let mut out = vec![0x1b];
            out.append(&mut inner);
            return Ok(out);
        }
    }
    Err(ApiError::invalid_params(format!(
        "unknown key: '{}'",
        chord.trim()
    )))
}
