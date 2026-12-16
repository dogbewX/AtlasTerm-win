//! Symbolic key chord to terminal byte encoding.

use super::wire::ApiError;

const MAX_CHORD_BYTES: usize = 32;

/// Encodes a chord such as `enter`, `ctrl+c` or `alt+x` into PTY bytes.
pub fn encode_key(chord: &str) -> Result<Vec<u8>, ApiError> {
    let trimmed = chord.trim();
    let unknown = || {
        ApiError::invalid_params(format!(
            "unknown key: '{}'",
            trimmed.chars().take(MAX_CHORD_BYTES).collect::<String>()
        ))
    };
    if trimmed.len() > MAX_CHORD_BYTES {
        return Err(unknown());
    }
    let key = trimmed.to_lowercase();
    if let Some(b) = base_key(&key) {
        return Ok(b);
    }
    if let Some(rest) = key.strip_prefix("alt+") {
        let mut chars = rest.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            let mut out = vec![0x1b];
            out.extend_from_slice(c.to_string().as_bytes());
            return Ok(out);
        }
        if let Some(mut inner) = base_key(rest) {
            let mut out = vec![0x1b];
            out.append(&mut inner);
            return Ok(out);
        }
    }
    Err(unknown())
}

/// Non-recursive lookup of named keys and `ctrl+` chords (input already lowercased).
fn base_key(key: &str) -> Option<Vec<u8>> {
    let named: Option<&[u8]> = match key {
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
        return Some(b.to_vec());
    }
    for sep in ["ctrl+", "ctrl-"] {
        if let Some(rest) = key.strip_prefix(sep) {
            if let [c @ b'a'..=b'z'] = rest.as_bytes() {
                return Some(vec![c - b'a' + 1]);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::wire::ApiErrorCode;

    #[test]
    fn key_encoder_named_keys() {
        let cases: &[(&str, &[u8])] = &[
            ("enter", b"\r"),
            ("esc", b"\x1b"),
            ("tab", b"\t"),
            ("shift+tab", b"\x1b[Z"),
            ("backspace", b"\x7f"),
            ("delete", b"\x1b[3~"),
            ("up", b"\x1b[A"),
            ("down", b"\x1b[B"),
            ("right", b"\x1b[C"),
            ("left", b"\x1b[D"),
            ("home", b"\x1b[H"),
            ("end", b"\x1b[F"),
            ("pageup", b"\x1b[5~"),
            ("pagedown", b"\x1b[6~"),
        ];
        for (k, v) in cases {
            assert_eq!(encode_key(k).unwrap(), *v, "{k}");
        }
    }

    #[test]
    fn key_encoder_rejects_pathological_chord() {
        let err = encode_key(&"alt+".repeat(100_000)).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::InvalidParams);
    }

    #[test]
    fn key_encoder_ctrl_and_alt() {
        for (i, c) in ('a'..='z').enumerate() {
            assert_eq!(encode_key(&format!("ctrl+{c}")).unwrap(), vec![i as u8 + 1]);
        }
        assert_eq!(encode_key("Ctrl+C").unwrap(), vec![0x03]);
        assert_eq!(encode_key("alt+x").unwrap(), b"\x1bx");
        assert_eq!(encode_key("alt+enter").unwrap(), b"\x1b\r");
    }

    #[test]
    fn key_encoder_unknown_is_invalid_params() {
        for k in ["", "ctrl+1", "hyper+x", "alt+nope"] {
            let e = encode_key(k).unwrap_err();
            assert_eq!(e.code, ApiErrorCode::InvalidParams, "{k}");
        }
    }
}
