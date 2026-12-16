//! Terminal themes and status palettes matching AtlasTerm's design system.

use serde::{Deserialize, Serialize};

pub mod custom;

pub use custom::{load_custom_themes, CustomTheme, RESERVED_THEME_IDS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppearanceMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeVariant {
    Light,
    #[default]
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn from_hex(hex: &str) -> Option<Self> {
        let trimmed = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
        if trimmed.len() != 6 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(trimmed, 16).ok()?;
        Some(Self {
            r: ((value >> 16) & 0xFF) as u8,
            g: ((value >> 8) & 0xFF) as u8,
            b: (value & 0xFF) as u8,
        })
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// WCAG relative luminance in `[0.0, 1.0]`.
    pub fn relative_luminance(self) -> f64 {
        fn channel(byte: u8) -> f64 {
            let c = f64::from(byte) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(self.r) + 0.7152 * channel(self.g) + 0.0722 * channel(self.b)
    }

    /// WCAG contrast ratio against another colour.
    pub fn contrast_ratio(self, other: Self) -> f64 {
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
        let lighter = l1.max(l2);
        let darker = l1.min(l2);
        (lighter + 0.05) / (darker + 0.05)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalTheme {
    pub name: String,
    #[serde(default)]
    pub variant: ThemeVariant,
    pub background: Rgb,
    pub foreground: Rgb,
    pub cursor: Rgb,
    pub selection: Rgb,
    pub ansi: Vec<Rgb>,
}

impl TerminalTheme {
    /// Atlas Dark — default dark palette matching macOS AtlasTerm.
    pub fn atlas_dark() -> Self {
        Self {
            name: "Atlas Dark".to_string(),
            variant: ThemeVariant::Dark,
            background: Rgb::new(0x0D, 0x11, 0x17),
            foreground: Rgb::new(0xE6, 0xED, 0xF3),
            cursor: Rgb::new(0xE6, 0xED, 0xF3),
            selection: Rgb::new(0x26, 0x4F, 0x78),
            ansi: vec![
                Rgb::new(0x65, 0x6C, 0x76), // 0 black
                Rgb::new(0xFF, 0x7B, 0x72), // 1 red
                Rgb::new(0x3F, 0xB9, 0x50), // 2 green
                Rgb::new(0xD2, 0x99, 0x22), // 3 yellow
                Rgb::new(0x58, 0xA6, 0xFF), // 4 blue
                Rgb::new(0xBC, 0x8C, 0xFF), // 5 magenta
                Rgb::new(0x39, 0xC5, 0xCF), // 6 cyan
                Rgb::new(0xB1, 0xBA, 0xC4), // 7 white
                Rgb::new(0x6E, 0x76, 0x81), // 8 bright black
                Rgb::new(0xFF, 0xA1, 0x98), // 9 bright red
                Rgb::new(0x56, 0xD3, 0x64), // 10 bright green
                Rgb::new(0xE3, 0xB3, 0x41), // 11 bright yellow
                Rgb::new(0x79, 0xC0, 0xFF), // 12 bright blue
                Rgb::new(0xD2, 0xA8, 0xFF), // 13 bright magenta
                Rgb::new(0x56, 0xD4, 0xDD), // 14 bright cyan
                Rgb::new(0xF0, 0xF6, 0xFC), // 15 bright white
            ],
        }
    }

    /// Atlas Light — GitHub-light-inspired palette matching macOS AtlasTerm.
    pub fn atlas_light() -> Self {
        Self {
            name: "Atlas Light".to_string(),
            variant: ThemeVariant::Light,
            background: Rgb::new(0xFF, 0xFF, 0xFF),
            foreground: Rgb::new(0x1F, 0x23, 0x28),
            cursor: Rgb::new(0x1F, 0x23, 0x28),
            selection: Rgb::new(0xAD, 0xD6, 0xFF),
            ansi: vec![
                Rgb::new(0x24, 0x29, 0x2F), // 0 black
                Rgb::new(0xCF, 0x22, 0x2E), // 1 red
                Rgb::new(0x11, 0x63, 0x29), // 2 green
                Rgb::new(0x4D, 0x2D, 0x00), // 3 yellow
                Rgb::new(0x09, 0x69, 0xDA), // 4 blue
                Rgb::new(0x82, 0x50, 0xDF), // 5 magenta
                Rgb::new(0x1B, 0x7C, 0x83), // 6 cyan
                Rgb::new(0x6E, 0x77, 0x81), // 7 white
                Rgb::new(0x57, 0x60, 0x6A), // 8 bright black
                Rgb::new(0xA4, 0x0E, 0x26), // 9 bright red
                Rgb::new(0x1A, 0x7F, 0x37), // 10 bright green
                Rgb::new(0x63, 0x3C, 0x01), // 11 bright yellow
                Rgb::new(0x21, 0x8B, 0xFF), // 12 bright blue
                Rgb::new(0xA4, 0x75, 0xF9), // 13 bright magenta
                Rgb::new(0x31, 0x92, 0xAA), // 14 bright cyan
                Rgb::new(0x8C, 0x95, 0x9F), // 15 bright white
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusPalette {
    pub blocked: &'static str,
    pub done: &'static str,
    pub working: &'static str,
}

impl StatusPalette {
    pub const DARK: Self = Self {
        blocked: "#F5A524",
        done: "#3FB950",
        working: "#58A6FF",
    };

    pub const LIGHT: Self = Self {
        blocked: "#9A6700",
        done: "#1A7F37",
        working: "#0969DA",
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_mode_defaults_to_system() {
        assert_eq!(AppearanceMode::default(), AppearanceMode::System);
    }

    #[test]
    fn hex_parsing_and_formatting_round_trip() {
        let color = Rgb::from_hex("#0D1117").expect("valid hex");
        assert_eq!(color, Rgb::new(0x0D, 0x11, 0x17));
        assert_eq!(color.to_hex(), "#0D1117");
        assert!(Rgb::from_hex("#FFF").is_none());
        assert!(Rgb::from_hex("ZZZZZZ").is_none());
    }

    #[test]
    fn built_in_themes_meet_contrast_thresholds() {
        for theme in [TerminalTheme::atlas_dark(), TerminalTheme::atlas_light()] {
            assert_eq!(theme.ansi.len(), 16, "{} must have 16 ANSI colors", theme.name);
            assert!(
                theme.foreground.contrast_ratio(theme.background) >= 7.0,
                "{} foreground contrast too low",
                theme.name
            );
            for (idx, color) in theme.ansi.iter().enumerate() {
                let ratio = color.contrast_ratio(theme.background);
                assert!(
                    ratio >= 3.0,
                    "{} ANSI color {idx} ({}) contrast {ratio:.2} < 3.0",
                    theme.name,
                    color.to_hex()
                );
            }
        }
    }

    #[test]
    fn theme_json_without_variant_defaults_to_dark() {
        let json = r##"{
            "name": "Custom",
            "background": {"r": 13, "g": 17, "b": 23},
            "foreground": {"r": 230, "g": 237, "b": 243},
            "cursor": {"r": 230, "g": 237, "b": 243},
            "selection": {"r": 38, "g": 79, "b": 120},
            "ansi": []
        }"##;
        let decoded: TerminalTheme = serde_json::from_str(json).expect("decode theme");
        assert_eq!(decoded.variant, ThemeVariant::Dark);
    }
}
