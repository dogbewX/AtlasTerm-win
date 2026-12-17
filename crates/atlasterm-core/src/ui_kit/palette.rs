//! Chrome palettes for the native shell (spec 08 §3.1).

use crate::theme::{Rgb, ThemeVariant};

/// Window-chrome colors. `elevated` doubles as the hover fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiPalette {
    pub variant: ThemeVariant,
    pub canvas: Rgb,
    pub panel: Rgb,
    pub elevated: Rgb,
    pub border: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub blocked: Rgb,
    pub done: Rgb,
    pub working: Rgb,
}

impl UiPalette {
    pub const fn atlas_dark() -> Self {
        Self {
            variant: ThemeVariant::Dark,
            canvas: Rgb::new(0x0D, 0x11, 0x17),
            panel: Rgb::new(0x16, 0x1B, 0x22),
            elevated: Rgb::new(0x21, 0x26, 0x2D),
            border: Rgb::new(0x30, 0x36, 0x3D),
            text: Rgb::new(0xE6, 0xED, 0xF3),
            muted: Rgb::new(0x8B, 0x94, 0x9E),
            blocked: Rgb::new(0xF5, 0xA5, 0x24),
            done: Rgb::new(0x3F, 0xB9, 0x50),
            working: Rgb::new(0x58, 0xA6, 0xFF),
        }
    }

    pub const fn atlas_light() -> Self {
        Self {
            variant: ThemeVariant::Light,
            canvas: Rgb::new(0xFF, 0xFF, 0xFF),
            panel: Rgb::new(0xF6, 0xF8, 0xFA),
            elevated: Rgb::new(0xEA, 0xEE, 0xF2),
            border: Rgb::new(0xD0, 0xD7, 0xDE),
            text: Rgb::new(0x1F, 0x23, 0x28),
            muted: Rgb::new(0x65, 0x6D, 0x76),
            blocked: Rgb::new(0x9A, 0x67, 0x00),
            done: Rgb::new(0x1A, 0x7F, 0x37),
            working: Rgb::new(0x09, 0x69, 0xDA),
        }
    }

    pub const fn for_variant(variant: ThemeVariant) -> Self {
        match variant {
            ThemeVariant::Dark => Self::atlas_dark(),
            ThemeVariant::Light => Self::atlas_light(),
        }
    }

    /// Hover fill (alias of `elevated`).
    pub const fn hover(&self) -> Rgb {
        self.elevated
    }
}

impl Default for UiPalette {
    fn default() -> Self {
        Self::for_variant(ThemeVariant::default())
    }
}
