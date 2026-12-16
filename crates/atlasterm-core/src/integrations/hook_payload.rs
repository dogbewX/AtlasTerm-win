//! Reads an agent's session id from what its hook receives: an environment variable, or the JSON on
//! stdin.

use std::collections::HashMap;

use serde_json::Value;

use crate::agents::manifest::bundled_manifests;

/// The environment variable tried first when `--session-env` is not given.
pub fn default_session_env(kind: &str) -> Option<&'static str> {
    (kind == "antigravity").then_some("ANTIGRAVITY_CONVERSATION_ID")
}

/// The stdin JSON fields tried in order when `--field` is not given.
pub fn default_fields(kind: &str) -> Vec<String> {
    let fields: &[&str] = match kind {
        "claude" | "codex" => &["session_id"],
        "antigravity" => &["conversationId"],
        "copilot" => &["sessionId"],
        _ => &[],
    };
    fields.iter().map(|f| (*f).to_string()).collect()
}

/// True when `value` matches `^[A-Za-z0-9._:-]{1,128}$`.
pub fn is_valid_session_ref(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// The env var (when non-empty) wins; otherwise the first non-empty string field of the stdin
/// object. `None` when nothing is found or the value is not a valid session ref.
pub fn session_id(
    stdin: &[u8],
    kind: &str,
    fields: &[String],
    session_env: Option<&str>,
    env: &HashMap<String, String>,
) -> Option<String> {
    if let Some(name) = session_env.or_else(|| default_session_env(kind)) {
        if let Some(value) = env.get(name).filter(|v| !v.is_empty()) {
            return is_valid_session_ref(value).then(|| value.clone());
        }
    }
    if stdin.is_empty() {
        return None;
    }
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(stdin) else {
        return None;
    };
    let defaults;
    let fields = if fields.is_empty() {
        defaults = default_fields(kind);
        &defaults
    } else {
        fields
    };
    for field in fields {
        if let Some(value) = object.get(field).and_then(Value::as_str).filter(|v| !v.is_empty()) {
            return is_valid_session_ref(value).then(|| value.to_string());
        }
    }
    None
}

/// The bundled manifest's `resumeCommand` template for `kind` with `{id}` replaced.
pub fn resume_command(kind: &str, id: &str) -> Option<Vec<String>> {
    let manifests = bundled_manifests().ok()?;
    let template = manifests.into_iter().find(|m| m.id == kind)?.resume_command?;
    Some(template.iter().map(|part| part.replace("{id}", id)).collect())
}
