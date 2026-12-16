//! What counts as an offerable update: newer version and an allow-listed download URL.

use super::manifest::UpdateEntry;
use super::version::AppVersion;

pub const ALLOWED_HOST: &str = "github.com";
pub const ALLOWED_PATH_PREFIX: &str = "/dogbewX/AtlasSuite/";

pub struct UpdatePolicy;

impl UpdatePolicy {
    /// True only for `https://github.com/dogbewX/AtlasSuite/…` with no user info, no port,
    /// and no backslash, whitespace or control characters. Hand-parsed on purpose.
    pub fn is_allowed_download(url: &str) -> bool {
        if url
            .chars()
            .any(|c| c == '\\' || c.is_whitespace() || c.is_control())
        {
            return false;
        }
        let Some((scheme, rest)) = url.split_once("://") else {
            return false;
        };
        if !scheme.eq_ignore_ascii_case("https") {
            return false;
        }
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, path_and_more) = rest.split_at(authority_end);
        if authority.contains('@') || authority.contains(':') {
            return false;
        }
        if !authority.eq_ignore_ascii_case(ALLOWED_HOST) {
            return false;
        }
        path_and_more.starts_with(ALLOWED_PATH_PREFIX)
    }

    /// Both versions comparable, remote newer than current, and an allowed download URL.
    pub fn should_offer(current: &str, entry: &UpdateEntry) -> bool {
        let (Some(local), Some(remote)) = (
            AppVersion::parse(current),
            AppVersion::parse(&entry.version),
        ) else {
            return false;
        };
        remote > local && Self::is_allowed_download(&entry.download_url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str =
        "https://github.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/x.exe";

    #[test]
    fn allow_list() {
        assert!(UpdatePolicy::is_allowed_download(GOOD));
        assert!(UpdatePolicy::is_allowed_download(
            "HTTPS://GitHub.com/dogbewX/AtlasSuite/raw/main/x.exe"
        ));
        for bad in [
            "http://github.com/dogbewX/AtlasSuite/raw/main/x.exe",
            "https://evil@github.com/dogbewX/AtlasSuite/raw/main/x.exe",
            "https://github.com:443/dogbewX/AtlasSuite/raw/main/x.exe",
            "https://github.com/other/AtlasSuite/raw/main/x.exe",
            "https://raw.githubusercontent.com/dogbewX/AtlasSuite/main/x.exe",
            "https://github.com/dogbewX/AtlasSuite/raw\\main/x.exe",
            "https://github.com/dogbewX/AtlasSuite/raw main/x.exe",
            "https://github.com/dogbewX/AtlasSuite",
            "https://github.com.evil.com/dogbewX/AtlasSuite/x.exe",
            "https://github.com/dogbewx/AtlasSuite/x.exe",
            "github.com/dogbewX/AtlasSuite/x.exe",
            "",
        ] {
            assert!(!UpdatePolicy::is_allowed_download(bad), "{bad}");
        }
    }

    #[test]
    fn should_offer_rules() {
        let entry = |v: &str, url: &str| UpdateEntry {
            version: v.into(),
            released: None,
            download_url: url.into(),
            zip_url: None,
        };
        assert!(UpdatePolicy::should_offer("0.1.0", &entry("0.2.0", GOOD)));
        assert!(!UpdatePolicy::should_offer("0.2.0", &entry("0.2", GOOD)));
        assert!(!UpdatePolicy::should_offer("0.1.0", &entry("x", GOOD)));
        assert!(!UpdatePolicy::should_offer("dev", &entry("0.2.0", GOOD)));
        assert!(!UpdatePolicy::should_offer(
            "0.1.0",
            &entry("0.2.0", "https://example.com/dogbewX/AtlasSuite/x.exe")
        ));
    }
}
