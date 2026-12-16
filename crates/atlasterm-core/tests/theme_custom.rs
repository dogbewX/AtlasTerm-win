//! Acceptance tests for `theme` defaults and custom themes (spec A.2, A.6, criterion 5).
//!
//! Run with `cargo test -p atlasterm-core theme::`.

#[path = "support/prefs.rs"]
mod support;

mod theme {
    use crate::support::*;
    use atlasterm_core::theme::{load_custom_themes, AppearanceMode, TerminalTheme};

    fn theme_json(name: &str, ansi_count: usize) -> String {
        let mut theme = serde_json::to_value(TerminalTheme::atlas_dark()).unwrap();
        theme["name"] = serde_json::Value::String(name.to_string());
        let mut ansi = theme["ansi"].as_array().unwrap()[..ansi_count.min(16)].to_vec();
        while ansi.len() < ansi_count {
            ansi.push(ansi[0].clone());
        }
        theme["ansi"] = serde_json::Value::Array(ansi);
        theme.to_string()
    }

    #[test]
    fn appearance_mode_defaults_to_system() {
        assert_eq!(AppearanceMode::default(), AppearanceMode::System);
    }

    #[test]
    fn loads_valid_theme_with_file_stem_id() {
        let dir = temp_dir("themes-valid");
        write(&dir.join("solarized.json"), &theme_json("Solarized", 16));
        let themes = load_custom_themes(&dir);
        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0].id, "solarized");
        assert_eq!(themes[0].theme.name, "Solarized");
        assert_eq!(themes[0].theme.ansi.len(), 16);
        assert_eq!(
            themes[0].theme.background,
            TerminalTheme::atlas_dark().background
        );
    }

    #[test]
    fn loads_in_name_order() {
        let dir = temp_dir("themes-order");
        write(&dir.join("zenburn.json"), &theme_json("Zenburn", 16));
        write(&dir.join("dracula.json"), &theme_json("Dracula", 16));
        let ids: Vec<String> = load_custom_themes(&dir).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, strings(&["dracula", "zenburn"]));
    }

    #[test]
    fn skips_invalid_short_and_reserved() {
        let dir = temp_dir("themes-skip");
        write(&dir.join("broken.json"), "{ nope");
        write(&dir.join("short.json"), &theme_json("Short", 8));
        write(&dir.join("atlas-dark.json"), &theme_json("Fake Dark", 16));
        write(&dir.join("atlas-light.json"), &theme_json("Fake Light", 16));
        write(&dir.join("match.json"), &theme_json("Fake Match", 16));
        write(&dir.join("notes.txt"), &theme_json("Not Json Ext", 16));
        write(&dir.join("ok.json"), &theme_json("Ok", 16));
        let ids: Vec<String> = load_custom_themes(&dir).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, strings(&["ok"]));
    }

    #[test]
    fn missing_dir_gives_empty() {
        let dir = temp_dir("themes-missing").join("themes");
        assert!(load_custom_themes(&dir).is_empty());
    }
}
