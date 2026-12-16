//! Dotted numeric versions: `1.0 == 1.0.0`, `1.0.10 > 1.0.9`, a leading `v` is tolerated.

use std::cmp::Ordering;
use std::fmt;

/// A comparable dotted version. Missing components count as 0.
#[derive(Debug, Clone)]
pub struct AppVersion {
    pub components: Vec<u64>,
}

impl AppVersion {
    /// Parses `1.2.3` / `v1.2`. Any empty or non-digit component gives `None`.
    pub fn parse(s: &str) -> Option<AppVersion> {
        let text = s
            .strip_prefix('v')
            .or_else(|| s.strip_prefix('V'))
            .unwrap_or(s);
        if text.is_empty() {
            return None;
        }
        let mut components = Vec::new();
        for piece in text.split('.') {
            if piece.is_empty() || !piece.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            components.push(piece.parse::<u64>().ok()?);
        }
        Some(AppVersion { components })
    }

    /// Compares two version strings; `None` when either is not comparable.
    pub fn compare(a: &str, b: &str) -> Option<Ordering> {
        Some(AppVersion::parse(a)?.cmp(&AppVersion::parse(b)?))
    }
}

impl Ord for AppVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        let len = self.components.len().max(other.components.len());
        for i in 0..len {
            let a = self.components.get(i).copied().unwrap_or(0);
            let b = other.components.get(i).copied().unwrap_or(0);
            match a.cmp(&b) {
                Ordering::Equal => continue,
                other => return other,
            }
        }
        Ordering::Equal
    }
}

impl PartialOrd for AppVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for AppVersion {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for AppVersion {}

impl fmt::Display for AppVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts: Vec<String> = self.components.iter().map(u64::to_string).collect();
        f.write_str(&parts.join("."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> AppVersion {
        AppVersion::parse(s).expect(s)
    }

    #[test]
    fn version_table() {
        assert_eq!(v("1.0"), v("1.0.0"));
        assert!(v("1.0.10") > v("1.0.9"));
        assert!(v("2.0") > v("1.9.9"));
        assert_eq!(v("v1.2"), v("1.2"));
        assert_eq!(v("V3"), v("3.0"));
        assert!(AppVersion::parse("1.a").is_none());
        assert!(AppVersion::parse("").is_none());
        assert!(AppVersion::parse("1..2").is_none());
        assert!(AppVersion::parse("v").is_none());
        assert!(AppVersion::parse("1.2.").is_none());
        assert!(AppVersion::parse("+1").is_none());
        assert_eq!(v("v1.02.3").to_string(), "1.2.3");
        assert_eq!(AppVersion::compare("1.0", "1.0.1"), Some(Ordering::Less));
        assert_eq!(AppVersion::compare("x", "1"), None);
    }
}
