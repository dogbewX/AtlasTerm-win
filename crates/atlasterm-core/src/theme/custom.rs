//! User terminal themes loaded from `%LOCALAPPDATA%\AtlasTerm\themes\*.json`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use super::TerminalTheme;

/// Theme ids owned by the app; user files with these stems are skipped.
pub const RESERVED_THEME_IDS: &[&str] = &["match", "atlas-dark", "atlas-light"];

/// A user theme file decoded with the core [`TerminalTheme`] shape; `id` is the file stem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomTheme {
    pub id: String,
    pub theme: TerminalTheme,
}

/// Lists `*.json` files in `dir` in name order (non-JSON entries ignored; missing dir → empty).
pub(crate) fn json_files_sorted(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        })
        .collect();
    files.sort();
    files
}

/// Loads every valid custom theme in `dir`, skipping undecodable files, palettes with fewer
/// than 16 ANSI colours and reserved ids.
pub fn load_custom_themes(dir: &Path) -> Vec<CustomTheme> {
    json_files_sorted(dir)
        .into_iter()
        .filter_map(|path| {
            let id = path.file_stem()?.to_str()?.to_string();
            if RESERVED_THEME_IDS
                .iter()
                .any(|r| r.eq_ignore_ascii_case(&id))
            {
                return None;
            }
            let raw = fs::read_to_string(&path).ok()?;
            let theme: TerminalTheme = serde_json::from_str(&raw).ok()?;
            if theme.ansi.len() < 16 {
                return None;
            }
            Some(CustomTheme { id, theme })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atlasterm-themes-test-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn theme_json(ansi: usize) -> String {
        let mut t = TerminalTheme::atlas_dark();
        t.name = "Mine".into();
        t.ansi.truncate(ansi);
        serde_json::to_string(&t).unwrap()
    }

    #[test]
    fn loads_valid_and_skips_invalid_short_and_reserved() {
        let dir = temp_dir("mixed");
        fs::write(dir.join("solar.json"), theme_json(16)).unwrap();
        fs::write(dir.join("broken.json"), "{ nope").unwrap();
        fs::write(dir.join("short.json"), theme_json(8)).unwrap();
        fs::write(dir.join("atlas-dark.json"), theme_json(16)).unwrap();
        fs::write(dir.join("notes.txt"), theme_json(16)).unwrap();
        let themes = load_custom_themes(&dir);
        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0].id, "solar");
        assert_eq!(themes[0].theme.name, "Mine");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_dir_gives_empty() {
        let dir =
            std::env::temp_dir().join(format!("atlasterm-no-themes-{}", uuid::Uuid::new_v4()));
        assert!(load_custom_themes(&dir).is_empty());
    }
}
