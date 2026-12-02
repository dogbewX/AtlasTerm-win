//! Terminal themes and status palettes matching AtlasTerm's design system.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppearanceMode {
    System,
    Light,
    Dark,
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
