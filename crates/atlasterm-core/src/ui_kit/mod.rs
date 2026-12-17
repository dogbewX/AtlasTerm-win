//! Pure-Rust widget primitives for the native Direct2D shell (spec 08 §3).
//!
//! Layout math, palettes, hit-testing, press-and-hold, text editing and
//! scrolling live here with no Win32 dependency so every interaction is
//! unit-tested headlessly. `atlasterm-win` paints with these models.

pub mod geometry;
pub mod hit;
pub mod palette;
pub mod scroll;
pub mod text_input;

pub use geometry::{Insets, Point, Rect};
pub use hit::{
    CursorShape, HitEvent, HitId, HitRegion, HitRegistry, HoldStatus, HoldTracker, MouseButton,
    DOUBLE_CLICK_DISTANCE, DOUBLE_CLICK_MS, HOLD_CANCEL_DISTANCE, HOLD_DURATION_MS,
};
pub use palette::UiPalette;
pub use scroll::ScrollState;
pub use text_input::{
    Clipboard, KeyModifiers, MemoryClipboard, MonospaceMeasure, TextInputOutcome, TextInputState,
    TextKey, TextMeasure,
};
