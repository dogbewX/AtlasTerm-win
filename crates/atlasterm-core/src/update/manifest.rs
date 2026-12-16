//! Tolerant parser for AtlasSuite `versions.json` (`{"schema":1,"apps":{"<slug>":{...}}}`).
//! Every problem means "no update" (`None`).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The AtlasSuite feed every release build checks.
pub const FEED_URL: &str =
    "https://raw.githubusercontent.com/dogbewX/AtlasSuite/main/versions.json";
/// This app's key under `apps`.
pub const SLUG: &str = "atlasterm";
/// Bodies larger than this are rejected without parsing.
pub const MAX_MANIFEST_BYTES: usize = 65_536;
/// Highest `schema` this parser understands.
pub const SUPPORTED_SCHEMA: i64 = 1;

/// The Windows release described for one app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateEntry {
    pub version: String,
    pub released: Option<String>,
    pub download_url: String,
    pub zip_url: Option<String>,
}

pub struct UpdateManifest;

fn str_field(obj: &Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// An integral JSON number (not a bool, not a fraction).
fn integral(value: Option<&Value>) -> Option<i64> {
    let n = value?.as_number()?;
    if let Some(i) = n.as_i64() {
        return Some(i);
    }
    if n.as_u64().is_some() {
        return Some(i64::MAX);
    }
    let f = n.as_f64()?;
    if f.fract() == 0.0 && f.abs() < 1e15 {
        Some(f as i64)
    } else {
        None
    }
}

impl UpdateManifest {
    /// Resolves the Windows entry for `slug`. Order for the download URL: `windows` object
    /// (`installer`, `msi`, `zip`), `windows` string, then the app's `exe`, `msi`, `win_zip`.
    /// The mac `dmg` field is never used.
    pub fn entry(bytes: &[u8], slug: &str) -> Option<UpdateEntry> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return None;
        }
        let root: Value = serde_json::from_slice(bytes).ok()?;
        let root = root.as_object()?;
        let schema = integral(root.get("schema"))?;
        if schema > SUPPORTED_SCHEMA {
            return None;
        }
        let app = root.get("apps")?.as_object()?.get(slug)?.as_object()?;

        let windows_obj = app.get("windows").and_then(Value::as_object);
        let windows_str = app
            .get("windows")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let download_url = windows_obj
            .and_then(|w| {
                str_field(w, "installer")
                    .or_else(|| str_field(w, "msi"))
                    .or_else(|| str_field(w, "zip"))
            })
            .or(windows_str)
            .or_else(|| str_field(app, "exe"))
            .or_else(|| str_field(app, "msi"))
            .or_else(|| str_field(app, "win_zip"))?;

        let version = windows_obj
            .and_then(|w| str_field(w, "version"))
            .or_else(|| str_field(app, "version"))?;
        let released = windows_obj
            .and_then(|w| str_field(w, "released"))
            .or_else(|| str_field(app, "released"));
        let zip_url = windows_obj
            .and_then(|w| str_field(w, "zip"))
            .or_else(|| str_field(app, "win_zip"))
            .filter(|z| *z != download_url);

        Some(UpdateEntry {
            version,
            released,
            download_url,
            zip_url,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://github.com/dogbewX/AtlasSuite/raw/main/releases";

    fn entry(json: &str) -> Option<UpdateEntry> {
        UpdateManifest::entry(json.as_bytes(), SLUG)
    }

    #[test]
    fn mac_only_entry_is_no_update() {
        let json = format!(
            r#"{{"schema":1,"apps":{{"atlasterm":{{"version":"2.0.6","dmg":"{BASE}/mac/a.dmg"}}}}}}"#
        );
        assert_eq!(entry(&json), None);
    }

    #[test]
    fn windows_object_wins_and_overrides_version() {
        let json = format!(
            r#"{{"schema":1,"apps":{{"atlasterm":{{"version":"2.0.6","released":"2026-01-01","dmg":"{BASE}/mac/a.dmg","exe":"{BASE}/flat.exe",
            "windows":{{"version":"0.2.0","released":"2026-02-02","installer":"{BASE}/windows/atlasterm/a.exe","zip":"{BASE}/windows/atlasterm/a.zip"}}}},
            "atlasimage":{{"version":"9"}}}},"future":true}}"#
        );
        let e = entry(&json).unwrap();
        assert_eq!(e.version, "0.2.0");
        assert_eq!(e.released.as_deref(), Some("2026-02-02"));
        assert_eq!(e.download_url, format!("{BASE}/windows/atlasterm/a.exe"));
        assert_eq!(e.zip_url, Some(format!("{BASE}/windows/atlasterm/a.zip")));
    }

    #[test]
    fn windows_object_falls_back_to_msi_then_zip() {
        let json = r#"{"schema":1,"apps":{"atlasterm":{"version":"1.0","windows":{"msi":"m","zip":"z"}}}}"#;
        assert_eq!(entry(json).unwrap().download_url, "m");
        let json = r#"{"schema":1,"apps":{"atlasterm":{"version":"1.0","windows":{"zip":"z"}}}}"#;
        let e = entry(json).unwrap();
        assert_eq!(e.download_url, "z");
        assert_eq!(e.zip_url, None);
    }

    #[test]
    fn flat_fields_resolve_in_order() {
        let w = r#"{"schema":1,"apps":{"atlasterm":{"version":"1.1","released":"r","windows":"W","exe":"E"}}}"#;
        let e = entry(w).unwrap();
        assert_eq!(e.download_url, "W");
        assert_eq!(e.version, "1.1");
        assert_eq!(e.released.as_deref(), Some("r"));
        let exe = r#"{"schema":1,"apps":{"atlasterm":{"version":"1.1","exe":"E","msi":"M"}}}"#;
        assert_eq!(entry(exe).unwrap().download_url, "E");
        let msi = r#"{"schema":1,"apps":{"atlasterm":{"version":"1.1","msi":"M","win_zip":"Z"}}}"#;
        let e = entry(msi).unwrap();
        assert_eq!(e.download_url, "M");
        assert_eq!(e.zip_url.as_deref(), Some("Z"));
        let zip = r#"{"schema":1,"apps":{"atlasterm":{"version":"1.1","win_zip":"Z"}}}"#;
        let e = entry(zip).unwrap();
        assert_eq!(e.download_url, "Z");
        assert_eq!(e.zip_url, None);
    }

    #[test]
    fn rejections() {
        let ok = r#"{"schema":1,"apps":{"atlasterm":{"version":"1.1","exe":"E"}}}"#;
        assert!(entry(ok).is_some());
        assert!(entry(&ok.replace("\"schema\":1", "\"schema\":2")).is_none());
        assert!(entry(&ok.replace("\"schema\":1", "\"schema\":true")).is_none());
        assert!(entry(&ok.replace("\"schema\":1", "\"schema\":1.5")).is_none());
        assert!(entry(&ok.replace("\"schema\":1", "\"schema\":1.0")).is_some());
        assert!(entry(&ok.replace("\"schema\":1,", "")).is_none());
        assert!(UpdateManifest::entry(ok.as_bytes(), "missing").is_none());
        assert!(entry("{ nope").is_none());
        assert!(entry("[1]").is_none());
        let mut big = ok.to_string();
        big.push_str(&" ".repeat(MAX_MANIFEST_BYTES));
        assert!(entry(&big).is_none());
    }
}
