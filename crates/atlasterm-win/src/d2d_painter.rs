//! Direct2D + DirectWrite resource manager and primitive painter (spec 08 §2.3).
//!
//! Owns the `ID2D1Factory1`, the per-window `ID2D1HwndRenderTarget` (recreated on
//! `D2DERR_RECREATE_TARGET`), a solid-colour brush cache, and the DirectWrite text
//! formats for the terminal grid and the chrome. All coordinates are DIPs; the render
//! target is told the window DPI so Direct2D scales to device pixels.
//!
//! Font metrics ([`FontSet::new`]) only need an `IDWriteFactory`, so they can be built
//! (and tested) without creating any window.

use std::collections::HashMap;

use anyhow::{anyhow, Context, Result};
use atlasterm_core::theme::Rgb;
use atlasterm_core::ui_kit::{Point, Rect};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{BOOL, D2DERR_RECREATE_TARGET, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_UNKNOWN, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1Factory1, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_ALIASED, D2D1_CAP_STYLE_FLAT, D2D1_DASH_STYLE_CUSTOM,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_METRICS, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE,
    DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_GLYPH_METRICS, DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

/// Terminal font fallback stack, most preferred first.
pub const TERMINAL_FONT_STACK: [&str; 3] = ["Cascadia Mono", "Consolas", "Courier New"];
/// Chrome (proportional UI) font fallback stack, most preferred first.
pub const CHROME_FONT_STACK: [&str; 2] = ["Segoe UI Variable Text", "Segoe UI"];
/// Default terminal font size in DIPs.
pub const DEFAULT_TERMINAL_FONT_SIZE: f32 = 13.0;

/// Exact terminal cell metrics derived from the font face design metrics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellMetrics {
    /// Advance width of one cell (DIPs), from `GetDesignGlyphMetrics` of `M`.
    pub cell_width: f32,
    /// Line height of one cell (DIPs), `ascent + descent + lineGap`, snapped to device pixels.
    pub cell_height: f32,
    /// Distance from the cell top to the baseline (DIPs).
    pub baseline: f32,
    /// Font size the metrics were computed for (DIPs).
    pub font_size: f32,
}

/// Chrome font sizes (macOS points, mapped 1:1 to DIPs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiFontSize {
    S11,
    S12,
    S13,
    S15,
}

impl UiFontSize {
    pub const ALL: [UiFontSize; 4] = [Self::S11, Self::S12, Self::S13, Self::S15];

    pub fn dips(self) -> f32 {
        match self {
            Self::S11 => 11.0,
            Self::S12 => 12.0,
            Self::S13 => 13.0,
            Self::S15 => 15.0,
        }
    }
}

/// Which text format to draw chrome text with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiFont {
    Regular(UiFontSize),
    Semibold(UiFontSize),
    /// Monospaced badge/code font; only 11 and 12 are built (others fall back to 12).
    Mono(UiFontSize),
}

/// Horizontal alignment for [`D2DPainter::draw_text_clipped`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Leading,
    Center,
    Trailing,
}

impl TextAlign {
    fn to_dwrite(self) -> DWRITE_TEXT_ALIGNMENT {
        match self {
            Self::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
            Self::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Self::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
        }
    }
}

/// Terminal text style variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TermStyle {
    pub bold: bool,
    pub italic: bool,
}

/// DirectWrite factory plus every text format the shell paints with.
pub struct FontSet {
    factory: IDWriteFactory,
    terminal_family: String,
    chrome_family: String,
    metrics: CellMetrics,
    dpi: f32,
    terminal: [IDWriteTextFormat; 4],
    chrome_regular: Vec<IDWriteTextFormat>,
    chrome_semibold: Vec<IDWriteTextFormat>,
    mono_badge: Vec<IDWriteTextFormat>,
}

impl FontSet {
    /// Builds fonts and cell metrics for `terminal_font_size` DIPs at `dpi` (96 = 100%).
    /// Needs no window.
    pub fn new(terminal_font_size: f32, dpi: f32) -> Result<Self> {
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
            .context("DWriteCreateFactory")?;
        let collection = system_font_collection(&factory)?;
        let terminal_family = first_installed(&collection, &TERMINAL_FONT_STACK)
            .unwrap_or(TERMINAL_FONT_STACK[TERMINAL_FONT_STACK.len() - 1])
            .to_string();
        let chrome_family = first_installed(&collection, &CHROME_FONT_STACK)
            .unwrap_or(CHROME_FONT_STACK[CHROME_FONT_STACK.len() - 1])
            .to_string();
        let metrics = compute_cell_metrics(&collection, &terminal_family, terminal_font_size, dpi)?;
        let terminal = build_terminal_formats(&factory, &terminal_family, &metrics)?;

        let mut chrome_regular = Vec::new();
        let mut chrome_semibold = Vec::new();
        for size in UiFontSize::ALL {
            chrome_regular.push(chrome_format(
                &factory,
                &chrome_family,
                DWRITE_FONT_WEIGHT_NORMAL,
                size.dips(),
            )?);
            chrome_semibold.push(chrome_format(
                &factory,
                &chrome_family,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                size.dips(),
            )?);
        }
        let mono_badge = vec![
            chrome_format(&factory, &terminal_family, DWRITE_FONT_WEIGHT_NORMAL, 11.0)?,
            chrome_format(&factory, &terminal_family, DWRITE_FONT_WEIGHT_NORMAL, 12.0)?,
        ];

        Ok(Self {
            factory,
            terminal_family,
            chrome_family,
            metrics,
            dpi,
            terminal,
            chrome_regular,
            chrome_semibold,
            mono_badge,
        })
    }

    /// Recomputes terminal metrics and formats for a new DPI and/or font size.
    pub fn rebuild_terminal(&mut self, terminal_font_size: f32, dpi: f32) -> Result<()> {
        let collection = system_font_collection(&self.factory)?;
        let metrics =
            compute_cell_metrics(&collection, &self.terminal_family, terminal_font_size, dpi)?;
        self.terminal = build_terminal_formats(&self.factory, &self.terminal_family, &metrics)?;
        self.metrics = metrics;
        self.dpi = dpi;
        Ok(())
    }

    pub fn metrics(&self) -> CellMetrics {
        self.metrics
    }

    pub fn dpi(&self) -> f32 {
        self.dpi
    }

    pub fn terminal_family(&self) -> &str {
        &self.terminal_family
    }

    pub fn chrome_family(&self) -> &str {
        &self.chrome_family
    }

    pub fn dwrite(&self) -> &IDWriteFactory {
        &self.factory
    }

    pub fn terminal_format(&self, style: TermStyle) -> &IDWriteTextFormat {
        let index = usize::from(style.bold) | (usize::from(style.italic) << 1);
        &self.terminal[index]
    }

    pub fn ui_format(&self, font: UiFont) -> &IDWriteTextFormat {
        let size_index = |s: UiFontSize| UiFontSize::ALL.iter().position(|x| *x == s).unwrap_or(0);
        match font {
            UiFont::Regular(s) => &self.chrome_regular[size_index(s)],
            UiFont::Semibold(s) => &self.chrome_semibold[size_index(s)],
            UiFont::Mono(UiFontSize::S11) => &self.mono_badge[0],
            UiFont::Mono(_) => &self.mono_badge[1],
        }
    }
}

fn system_font_collection(factory: &IDWriteFactory) -> Result<IDWriteFontCollection> {
    let mut collection = None;
    unsafe { factory.GetSystemFontCollection(&mut collection, BOOL(0)) }
        .context("GetSystemFontCollection")?;
    collection.ok_or_else(|| anyhow!("no system font collection"))
}

fn find_family(collection: &IDWriteFontCollection, name: &str) -> Option<u32> {
    let mut index = 0u32;
    let mut exists = BOOL(0);
    let name = HSTRING::from(name);
    unsafe { collection.FindFamilyName(&name, &mut index, &mut exists) }.ok()?;
    exists.as_bool().then_some(index)
}

fn first_installed<'a>(collection: &IDWriteFontCollection, stack: &[&'a str]) -> Option<&'a str> {
    stack
        .iter()
        .copied()
        .find(|name| find_family(collection, name).is_some())
}

/// Snaps a DIP length up to a whole number of device pixels at `dpi`.
pub fn snap_up_to_pixels(dips: f32, dpi: f32) -> f32 {
    let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };
    (dips * scale).ceil() / scale
}

/// Reads the font-face design metrics of `family` and converts them to cell metrics.
pub fn compute_cell_metrics(
    collection: &IDWriteFontCollection,
    family: &str,
    font_size: f32,
    dpi: f32,
) -> Result<CellMetrics> {
    let index = find_family(collection, family)
        .ok_or_else(|| anyhow!("font family {family} is not installed"))?;
    unsafe {
        let family = collection.GetFontFamily(index)?;
        let font = family.GetFirstMatchingFont(
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
        )?;
        let face = font.CreateFontFace()?;
        let mut fm = DWRITE_FONT_METRICS::default();
        face.GetMetrics(&mut fm);
        if fm.designUnitsPerEm == 0 {
            return Err(anyhow!("font reports zero designUnitsPerEm"));
        }
        let codepoint = u32::from('M');
        let mut glyph = 0u16;
        face.GetGlyphIndices(&codepoint, 1, &mut glyph)?;
        let mut gm = DWRITE_GLYPH_METRICS::default();
        face.GetDesignGlyphMetrics(&glyph, 1, &mut gm, BOOL(0))?;

        let scale = font_size / f32::from(fm.designUnitsPerEm);
        let ascent = f32::from(fm.ascent) * scale;
        let descent = f32::from(fm.descent) * scale;
        let gap = f32::from(fm.lineGap.max(0)) * scale;
        let cell_width = gm.advanceWidth as f32 * scale;
        let cell_height = snap_up_to_pixels(ascent + descent + gap, dpi);
        // Centre the glyph box vertically inside the snapped cell.
        let baseline = ((cell_height - (ascent + descent)) / 2.0).max(0.0) + ascent;
        Ok(CellMetrics {
            cell_width,
            cell_height,
            baseline,
            font_size,
        })
    }
}

fn create_format(
    factory: &IDWriteFactory,
    family: &str,
    weight: DWRITE_FONT_WEIGHT,
    style: DWRITE_FONT_STYLE,
    size: f32,
) -> Result<IDWriteTextFormat> {
    let family = HSTRING::from(family);
    let format = unsafe {
        factory.CreateTextFormat(
            &family,
            None,
            weight,
            style,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )
    }
    .context("CreateTextFormat")?;
    unsafe { format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP) }?;
    Ok(format)
}

fn build_terminal_formats(
    factory: &IDWriteFactory,
    family: &str,
    metrics: &CellMetrics,
) -> Result<[IDWriteTextFormat; 4]> {
    let make = |bold: bool, italic: bool| -> Result<IDWriteTextFormat> {
        let format = create_format(
            factory,
            family,
            if bold {
                DWRITE_FONT_WEIGHT_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            },
            if italic {
                DWRITE_FONT_STYLE_ITALIC
            } else {
                DWRITE_FONT_STYLE_NORMAL
            },
            metrics.font_size,
        )?;
        // Uniform line spacing pins every fallback glyph to the same baseline.
        unsafe {
            format.SetLineSpacing(
                DWRITE_LINE_SPACING_METHOD_UNIFORM,
                metrics.cell_height,
                metrics.baseline,
            )
        }?;
        Ok(format)
    };
    Ok([
        make(false, false)?,
        make(true, false)?,
        make(false, true)?,
        make(true, true)?,
    ])
}

fn chrome_format(
    factory: &IDWriteFactory,
    family: &str,
    weight: DWRITE_FONT_WEIGHT,
    size: f32,
) -> Result<IDWriteTextFormat> {
    let format = create_format(factory, family, weight, DWRITE_FONT_STYLE_NORMAL, size)?;
    unsafe {
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        let sign = factory.CreateEllipsisTrimmingSign(&format)?;
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        format.SetTrimming(&trimming, &sign)?;
    }
    Ok(format)
}

/// Packs a colour plus alpha into the brush-cache key.
pub fn pack_color(color: Rgb, alpha: f32) -> u32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    (u32::from(color.r) << 24) | (u32::from(color.g) << 16) | (u32::from(color.b) << 8) | a
}

fn color_f(color: Rgb, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: alpha.clamp(0.0, 1.0),
    }
}

fn d2d_rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.width,
        bottom: r.y + r.height,
    }
}

fn d2d_point(p: Point) -> D2D_POINT_2F {
    D2D_POINT_2F { x: p.x, y: p.y }
}

/// Vector icons drawn by [`D2DPainter::draw_icon`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconKind {
    Sidebar,
    Inspector,
    Plus,
    Close,
    ChevronRight,
    ChevronDown,
    Folder,
    Repo,
    Worktree,
    Terminal,
    Grid2,
    Grid2Stacked,
    Grid3,
    Grid4,
    Expand,
    Play,
    BookmarkOutline,
    BookmarkFilled,
    Search,
    Settings,
    Check,
    Warning,
}

impl IconKind {
    pub const ALL: [IconKind; 22] = [
        Self::Sidebar,
        Self::Inspector,
        Self::Plus,
        Self::Close,
        Self::ChevronRight,
        Self::ChevronDown,
        Self::Folder,
        Self::Repo,
        Self::Worktree,
        Self::Terminal,
        Self::Grid2,
        Self::Grid2Stacked,
        Self::Grid3,
        Self::Grid4,
        Self::Expand,
        Self::Play,
        Self::BookmarkOutline,
        Self::BookmarkFilled,
        Self::Search,
        Self::Settings,
        Self::Check,
        Self::Warning,
    ];
}

/// One icon drawing primitive in unit space (`0..1` on both axes).
#[derive(Debug, Clone, PartialEq)]
pub enum IconPrim {
    /// Open or closed polyline; `fill` fills the closed shape instead of stroking.
    Path {
        points: Vec<(f32, f32)>,
        closed: bool,
        fill: bool,
    },
    /// Stroked rectangle `(x, y, w, h)`.
    Rect(f32, f32, f32, f32),
    /// Circle `(cx, cy, r)`, stroked or filled.
    Circle(f32, f32, f32, bool),
}

fn line(a: (f32, f32), b: (f32, f32)) -> IconPrim {
    IconPrim::Path {
        points: vec![a, b],
        closed: false,
        fill: false,
    }
}

fn poly(points: &[(f32, f32)], closed: bool, fill: bool) -> IconPrim {
    IconPrim::Path {
        points: points.to_vec(),
        closed,
        fill,
    }
}

/// Unit-space geometry for each icon. Pure so it can be unit tested.
pub fn icon_primitives(kind: IconKind) -> Vec<IconPrim> {
    use IconPrim::{Circle, Rect as R};
    match kind {
        IconKind::Sidebar => vec![R(0.1, 0.15, 0.8, 0.7), line((0.4, 0.15), (0.4, 0.85))],
        IconKind::Inspector => vec![R(0.1, 0.15, 0.8, 0.7), line((0.6, 0.15), (0.6, 0.85))],
        IconKind::Plus => vec![line((0.5, 0.2), (0.5, 0.8)), line((0.2, 0.5), (0.8, 0.5))],
        IconKind::Close => vec![
            line((0.25, 0.25), (0.75, 0.75)),
            line((0.75, 0.25), (0.25, 0.75)),
        ],
        IconKind::ChevronRight => vec![poly(
            &[(0.38, 0.22), (0.66, 0.5), (0.38, 0.78)],
            false,
            false,
        )],
        IconKind::ChevronDown => vec![poly(
            &[(0.22, 0.38), (0.5, 0.66), (0.78, 0.38)],
            false,
            false,
        )],
        IconKind::Folder => vec![poly(
            &[
                (0.1, 0.25),
                (0.4, 0.25),
                (0.48, 0.35),
                (0.9, 0.35),
                (0.9, 0.8),
                (0.1, 0.8),
            ],
            true,
            false,
        )],
        IconKind::Repo => vec![
            R(0.22, 0.12, 0.56, 0.62),
            line((0.22, 0.6), (0.78, 0.6)),
            poly(
                &[
                    (0.4, 0.74),
                    (0.4, 0.9),
                    (0.48, 0.84),
                    (0.56, 0.9),
                    (0.56, 0.74),
                ],
                false,
                false,
            ),
        ],
        IconKind::Worktree => vec![
            Circle(0.3, 0.2, 0.1, false),
            Circle(0.3, 0.8, 0.1, false),
            Circle(0.72, 0.38, 0.1, false),
            line((0.3, 0.3), (0.3, 0.7)),
            poly(&[(0.72, 0.48), (0.72, 0.55), (0.3, 0.65)], false, false),
        ],
        IconKind::Terminal => vec![
            R(0.08, 0.15, 0.84, 0.7),
            poly(&[(0.24, 0.36), (0.38, 0.5), (0.24, 0.64)], false, false),
            line((0.45, 0.66), (0.66, 0.66)),
        ],
        IconKind::Grid2 => vec![R(0.1, 0.15, 0.8, 0.7), line((0.5, 0.15), (0.5, 0.85))],
        IconKind::Grid2Stacked => vec![R(0.1, 0.15, 0.8, 0.7), line((0.1, 0.5), (0.9, 0.5))],
        IconKind::Grid3 => vec![
            R(0.1, 0.15, 0.8, 0.7),
            line((0.5, 0.15), (0.5, 0.85)),
            line((0.5, 0.5), (0.9, 0.5)),
        ],
        IconKind::Grid4 => vec![
            R(0.1, 0.15, 0.8, 0.7),
            line((0.5, 0.15), (0.5, 0.85)),
            line((0.1, 0.5), (0.9, 0.5)),
        ],
        IconKind::Expand => vec![
            poly(&[(0.15, 0.4), (0.15, 0.15), (0.4, 0.15)], false, false),
            poly(&[(0.6, 0.15), (0.85, 0.15), (0.85, 0.4)], false, false),
            poly(&[(0.85, 0.6), (0.85, 0.85), (0.6, 0.85)], false, false),
            poly(&[(0.4, 0.85), (0.15, 0.85), (0.15, 0.6)], false, false),
        ],
        IconKind::Play => vec![poly(&[(0.3, 0.2), (0.8, 0.5), (0.3, 0.8)], true, true)],
        IconKind::BookmarkOutline => vec![poly(BOOKMARK, true, false)],
        IconKind::BookmarkFilled => vec![poly(BOOKMARK, true, true)],
        IconKind::Search => vec![
            Circle(0.42, 0.42, 0.24, false),
            line((0.6, 0.6), (0.85, 0.85)),
        ],
        IconKind::Settings => {
            let mut prims = vec![Circle(0.5, 0.5, 0.14, false), Circle(0.5, 0.5, 0.28, false)];
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::FRAC_PI_4;
                let (s, c) = angle.sin_cos();
                prims.push(line(
                    (0.5 + 0.28 * c, 0.5 + 0.28 * s),
                    (0.5 + 0.4 * c, 0.5 + 0.4 * s),
                ));
            }
            prims
        }
        IconKind::Check => vec![poly(
            &[(0.2, 0.52), (0.42, 0.74), (0.8, 0.28)],
            false,
            false,
        )],
        IconKind::Warning => vec![
            poly(&[(0.5, 0.12), (0.9, 0.85), (0.1, 0.85)], true, false),
            line((0.5, 0.38), (0.5, 0.6)),
            Circle(0.5, 0.72, 0.03, true),
        ],
    }
}

const BOOKMARK: &[(f32, f32)] = &[
    (0.28, 0.12),
    (0.72, 0.12),
    (0.72, 0.88),
    (0.5, 0.68),
    (0.28, 0.88),
];

/// Outcome of [`D2DPainter::end_draw`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameResult {
    Presented,
    /// The device was lost; the target was dropped and the caller should repaint.
    TargetRecreated,
}

/// Direct2D painter bound to one window.
pub struct D2DPainter {
    factory: ID2D1Factory1,
    fonts: FontSet,
    hwnd: HWND,
    dpi: f32,
    target: Option<ID2D1HwndRenderTarget>,
    brushes: HashMap<u32, ID2D1SolidColorBrush>,
    dash_style: Option<ID2D1StrokeStyle>,
    round_style: Option<ID2D1StrokeStyle>,
}

impl D2DPainter {
    /// Creates the factory and fonts. The render target is created lazily on first draw.
    pub fn new(hwnd: HWND, dpi: f32, terminal_font_size: f32) -> Result<Self> {
        let factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .context("D2D1CreateFactory")?;
        let fonts = FontSet::new(terminal_font_size, dpi)?;
        let dash_style = unsafe {
            ID2D1Factory::CreateStrokeStyle(
                &factory,
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_FLAT,
                    endCap: D2D1_CAP_STYLE_FLAT,
                    dashCap: D2D1_CAP_STYLE_FLAT,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_CUSTOM,
                    dashOffset: 0.0,
                },
                Some(&[4.0, 3.0]),
            )
        }
        .ok();
        let round_style = unsafe {
            ID2D1Factory::CreateStrokeStyle(
                &factory,
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: windows::Win32::Graphics::Direct2D::D2D1_CAP_STYLE_ROUND,
                    endCap: windows::Win32::Graphics::Direct2D::D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_FLAT,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )
        }
        .ok();
        Ok(Self {
            factory,
            fonts,
            hwnd,
            dpi,
            target: None,
            brushes: HashMap::new(),
            dash_style,
            round_style,
        })
    }

    pub fn fonts(&self) -> &FontSet {
        &self.fonts
    }

    pub fn metrics(&self) -> CellMetrics {
        self.fonts.metrics()
    }

    pub fn dpi(&self) -> f32 {
        self.dpi
    }

    /// Applies a new monitor DPI: updates the target (`SetDpi`) and recomputes cell metrics.
    pub fn set_dpi(&mut self, dpi: f32) -> Result<()> {
        self.dpi = dpi;
        if let Some(target) = &self.target {
            unsafe { target.SetDpi(dpi, dpi) };
        }
        let size = self.fonts.metrics().font_size;
        self.fonts.rebuild_terminal(size, dpi)
    }

    /// Changes the terminal font size (DIPs) and recomputes cell metrics.
    pub fn set_terminal_font_size(&mut self, size: f32) -> Result<()> {
        self.fonts.rebuild_terminal(size, self.dpi)
    }

    /// Resizes the render target to the client area in device pixels.
    pub fn resize(&mut self, width_px: u32, height_px: u32) {
        if let Some(target) = &self.target {
            let size = D2D_SIZE_U {
                width: width_px,
                height: height_px,
            };
            if unsafe { target.Resize(&size) }.is_err() {
                self.discard_target();
            }
        }
    }

    fn discard_target(&mut self) {
        self.target = None;
        self.brushes.clear();
    }

    fn ensure_target(&mut self) -> Result<&ID2D1HwndRenderTarget> {
        if self.target.is_none() {
            let mut rc = RECT::default();
            unsafe { GetClientRect(self.hwnd, &mut rc) }?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN,
                    alphaMode: D2D1_ALPHA_MODE_UNKNOWN,
                },
                dpiX: self.dpi,
                dpiY: self.dpi,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: self.hwnd,
                pixelSize: D2D_SIZE_U {
                    width: (rc.right - rc.left).max(1) as u32,
                    height: (rc.bottom - rc.top).max(1) as u32,
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let target = unsafe { self.factory.CreateHwndRenderTarget(&props, &hwnd_props) }
                .context("CreateHwndRenderTarget")?;
            unsafe { target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE) };
            self.brushes.clear();
            self.target = Some(target);
        }
        self.target
            .as_ref()
            .ok_or_else(|| anyhow!("no render target"))
    }

    /// Starts a frame and clears it to `clear`.
    pub fn begin_draw(&mut self, clear: Rgb) -> Result<()> {
        let target = self.ensure_target()?;
        unsafe {
            target.BeginDraw();
            target.Clear(Some(&color_f(clear, 1.0)));
        }
        Ok(())
    }

    /// Ends the frame; on `D2DERR_RECREATE_TARGET` drops the target and brush cache.
    pub fn end_draw(&mut self) -> Result<FrameResult> {
        let Some(target) = &self.target else {
            return Ok(FrameResult::TargetRecreated);
        };
        match unsafe { target.EndDraw(None, None) } {
            Ok(()) => Ok(FrameResult::Presented),
            Err(e) if e.code() == D2DERR_RECREATE_TARGET => {
                self.discard_target();
                Ok(FrameResult::TargetRecreated)
            }
            Err(e) => Err(e.into()),
        }
    }

    fn brush(&mut self, color: Rgb, alpha: f32) -> Option<ID2D1SolidColorBrush> {
        let key = pack_color(color, alpha);
        if let Some(brush) = self.brushes.get(&key) {
            return Some(brush.clone());
        }
        let target = self.target.as_ref()?;
        let brush = unsafe { target.CreateSolidColorBrush(&color_f(color, alpha), None) }.ok()?;
        self.brushes.insert(key, brush.clone());
        Some(brush)
    }

    /// Number of cached brushes (cleared on target recreation).
    pub fn cached_brush_count(&self) -> usize {
        self.brushes.len()
    }

    pub fn fill_rect(&mut self, rect: Rect, color: Rgb) {
        self.fill_rect_alpha(rect, color, 1.0);
    }

    pub fn fill_rect_alpha(&mut self, rect: Rect, color: Rgb, alpha: f32) {
        let Some(brush) = self.brush(color, alpha) else {
            return;
        };
        if let Some(target) = &self.target {
            unsafe { target.FillRectangle(&d2d_rect(rect), &brush) };
        }
    }

    pub fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, color: Rgb) {
        let Some(brush) = self.brush(color, 1.0) else {
            return;
        };
        if let Some(target) = &self.target {
            let rr = D2D1_ROUNDED_RECT {
                rect: d2d_rect(rect),
                radiusX: radius,
                radiusY: radius,
            };
            unsafe { target.FillRoundedRectangle(&rr, &brush) };
        }
    }

    /// 1 px hairline border, offset by 0.5 so it lands exactly on a pixel row.
    pub fn stroke_rect(&mut self, rect: Rect, color: Rgb) {
        let Some(brush) = self.brush(color, 1.0) else {
            return;
        };
        if let Some(target) = &self.target {
            let r = rect.inset(0.5, 0.5);
            unsafe { target.DrawRectangle(&d2d_rect(r), &brush, 1.0, None) };
        }
    }

    /// Dashed 1 px border used for empty grid slots.
    pub fn stroke_dashed_rect(&mut self, rect: Rect, color: Rgb) {
        let Some(brush) = self.brush(color, 1.0) else {
            return;
        };
        if let Some(target) = &self.target {
            let r = rect.inset(0.5, 0.5);
            unsafe { target.DrawRectangle(&d2d_rect(r), &brush, 1.0, self.dash_style.as_ref()) };
        }
    }

    pub fn draw_line(&mut self, a: Point, b: Point, color: Rgb, width: f32) {
        let Some(brush) = self.brush(color, 1.0) else {
            return;
        };
        if let Some(target) = &self.target {
            unsafe { target.DrawLine(d2d_point(a), d2d_point(b), &brush, width, None) };
        }
    }

    pub fn push_clip(&mut self, rect: Rect) {
        if let Some(target) = &self.target {
            unsafe { target.PushAxisAlignedClip(&d2d_rect(rect), D2D1_ANTIALIAS_MODE_ALIASED) };
        }
    }

    pub fn pop_clip(&mut self) {
        if let Some(target) = &self.target {
            unsafe { target.PopAxisAlignedClip() };
        }
    }

    /// Draws single-line chrome text clipped to `rect`, trimmed with an ellipsis.
    pub fn draw_text_clipped(
        &mut self,
        text: &str,
        font: UiFont,
        rect: Rect,
        color: Rgb,
        align: TextAlign,
    ) {
        let Some(brush) = self.brush(color, 1.0) else {
            return;
        };
        let Some(target) = &self.target else { return };
        let format = self.fonts.ui_format(font);
        let utf16: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let _ = format.SetTextAlignment(align.to_dwrite());
            target.DrawText(
                &utf16,
                format,
                &d2d_rect(rect),
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Draws terminal text with its top-left corner at `origin` (no clipping, no wrap).
    pub fn draw_terminal_text(&mut self, text: &str, origin: Point, style: TermStyle, color: Rgb) {
        let Some(brush) = self.brush(color, 1.0) else {
            return;
        };
        let Some(target) = &self.target else { return };
        let metrics = self.fonts.metrics();
        let format = self.fonts.terminal_format(style);
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let layout = D2D_RECT_F {
            left: origin.x,
            top: origin.y,
            right: origin.x + metrics.cell_width * (text.chars().count().max(1) as f32 + 2.0),
            bottom: origin.y + metrics.cell_height,
        };
        unsafe {
            target.DrawText(
                &utf16,
                format,
                &layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Draws a vector icon scaled into `rect` (square area centred in `rect`).
    pub fn draw_icon(&mut self, kind: IconKind, rect: Rect, color: Rgb) {
        let Some(brush) = self.brush(color, 1.0) else {
            return;
        };
        let Some(target) = self.target.clone() else {
            return;
        };
        let side = rect.width.min(rect.height);
        let ox = rect.x + (rect.width - side) / 2.0;
        let oy = rect.y + (rect.height - side) / 2.0;
        let map = |(x, y): (f32, f32)| D2D_POINT_2F {
            x: ox + x * side,
            y: oy + y * side,
        };
        let stroke = (side / 12.0).clamp(1.0, 2.0);
        for prim in icon_primitives(kind) {
            match prim {
                IconPrim::Rect(x, y, w, h) => unsafe {
                    let a = map((x, y));
                    let b = map((x + w, y + h));
                    let r = D2D_RECT_F {
                        left: a.x,
                        top: a.y,
                        right: b.x,
                        bottom: b.y,
                    };
                    target.DrawRectangle(&r, &brush, stroke, self.round_style.as_ref());
                },
                IconPrim::Circle(cx, cy, r, fill) => unsafe {
                    let e = D2D1_ELLIPSE {
                        point: map((cx, cy)),
                        radiusX: r * side,
                        radiusY: r * side,
                    };
                    if fill {
                        target.FillEllipse(&e, &brush);
                    } else {
                        target.DrawEllipse(&e, &brush, stroke, None);
                    }
                },
                IconPrim::Path {
                    points,
                    closed,
                    fill,
                } => {
                    let pts: Vec<D2D_POINT_2F> = points.into_iter().map(map).collect();
                    let _ = self.draw_path(&target, &pts, closed, fill, &brush, stroke);
                }
            }
        }
    }

    fn draw_path(
        &self,
        target: &ID2D1HwndRenderTarget,
        pts: &[D2D_POINT_2F],
        closed: bool,
        fill: bool,
        brush: &ID2D1SolidColorBrush,
        stroke: f32,
    ) -> Result<()> {
        let Some((first, rest)) = pts.split_first() else {
            return Ok(());
        };
        unsafe {
            let geometry = self.factory.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            sink.BeginFigure(
                *first,
                if fill {
                    D2D1_FIGURE_BEGIN_FILLED
                } else {
                    D2D1_FIGURE_BEGIN_HOLLOW
                },
            );
            sink.AddLines(rest);
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            sink.Close()?;
            if fill {
                target.FillGeometry(&geometry, brush, None);
            } else {
                target.DrawGeometry(&geometry, brush, stroke, self.round_style.as_ref());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_color_includes_alpha() {
        let c = Rgb::new(0x0D, 0x11, 0x17);
        assert_eq!(pack_color(c, 1.0), 0x0D1117FF);
        assert_eq!(pack_color(c, 0.0), 0x0D111700);
        assert_ne!(pack_color(c, 0.5), pack_color(c, 1.0));
    }

    #[test]
    fn snap_rounds_up_to_device_pixels() {
        assert_eq!(snap_up_to_pixels(16.2, 96.0), 17.0);
        assert_eq!(snap_up_to_pixels(16.2, 192.0), 16.5);
    }

    #[test]
    fn every_icon_has_geometry_in_unit_space() {
        for kind in IconKind::ALL {
            let prims = icon_primitives(kind);
            assert!(!prims.is_empty(), "{kind:?}");
            for prim in prims {
                let pts: Vec<(f32, f32)> = match prim {
                    IconPrim::Path { points, .. } => points,
                    IconPrim::Rect(x, y, w, h) => vec![(x, y), (x + w, y + h)],
                    IconPrim::Circle(x, y, r, _) => vec![(x - r, y - r), (x + r, y + r)],
                };
                for (x, y) in pts {
                    assert!(
                        (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y),
                        "{kind:?}"
                    );
                }
            }
        }
    }
}
