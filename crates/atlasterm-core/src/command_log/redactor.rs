//! Best-effort masking of secrets in commands, cwds, and captured output (spec 27 §B).

use regex::Regex;
use std::sync::LazyLock;

use crate::command_log::types::CapturedOutput;

pub const SECRET_MASK: &str = "•••••";

struct RedactionRule {
    regex: Regex,
    replacement: String,
}

static RULES: LazyLock<Vec<RedactionRule>> = LazyLock::new(|| {
    vec![
        // token=…, PASSWORD: …, api-key=…, Authorization: Bearer …, cookie=…
        RedactionRule {
            regex: Regex::new(
                r#"(?i)((?:token|secret|passw(?:or)?d|api[_-]?key|authorization|bearer|cookie)["']?\s*[=:]\s*)(?:(?:bearer|basic)\s+)?\S+"#,
            )
            .expect("valid key-value redaction regex"),
            replacement: format!("${{1}}{SECRET_MASK}"),
        },
        RedactionRule {
            regex: Regex::new(r"AKIA[0-9A-Z]{16}").expect("valid aws key regex"),
            replacement: SECRET_MASK.to_string(),
        },
        RedactionRule {
            regex: Regex::new(r"gh[pousr]_[A-Za-z0-9]{36}").expect("valid github token regex"),
            replacement: SECRET_MASK.to_string(),
        },
        RedactionRule {
            regex: Regex::new(r"(^|[^A-Za-z0-9])sk-[A-Za-z0-9_-]{20,}")
                .expect("valid sk-key regex"),
            replacement: format!("${{1}}{SECRET_MASK}"),
        },
        // mysql -uroot -psecret db -> -p•••••
        RedactionRule {
            regex: Regex::new(r"(\b(?:mysql|mariadb)[A-Za-z0-9_-]*\b[^\n]*?\s-p)(\S+)")
                .expect("valid mysql password regex"),
            replacement: format!("${{1}}{SECRET_MASK}"),
        },
        // https://user:pass@host -> https://user:•••••@host
        RedactionRule {
            regex: Regex::new(r"(://[^/\s:@]+:)[^/\s@]+@")
                .expect("valid url credentials regex"),
            replacement: format!("${{1}}{SECRET_MASK}@"),
        },
    ]
});

pub struct SecretRedactor;

impl SecretRedactor {
    pub fn redact(text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let mut current = text.to_string();
        for rule in RULES.iter() {
            current = rule
                .regex
                .replace_all(&current, rule.replacement.as_str())
                .into_owned();
        }
        current
    }

    pub fn redact_output(mut output: CapturedOutput) -> CapturedOutput {
        output.text = Self::redact(&output.text);
        output
    }
}
