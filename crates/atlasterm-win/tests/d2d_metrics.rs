//! Smoke tests for the native DirectWrite font stack. No window is created
//! (`WS_VISIBLE` is never used): metrics come straight from the font face.
#![cfg(windows)]

use atlasterm_core::theme::Rgb;
use atlasterm_win::d2d_painter::{FontSet, TermStyle, UiFont, UiFontSize, TERMINAL_FONT_STACK};
use atlasterm_win::terminal_painter::{background_runs, foreground_runs, TermCell};

#[test]
fn directwrite_cell_metrics_without_window() {
    let fonts = FontSet::new(13.0, 96.0).expect("DirectWrite fonts");
    let m = fonts.metrics();
    assert!(m.cell_width > 0.0, "cell_width = {}", m.cell_width);
    assert!(m.cell_height > 0.0, "cell_height = {}", m.cell_height);
    assert!(m.baseline > 0.0 && m.baseline < m.cell_height);
    assert!(TERMINAL_FONT_STACK.contains(&fonts.terminal_family()));
    // Every format is reachable.
    let _ = fonts.terminal_format(TermStyle {
        bold: true,
        italic: true,
    });
    let _ = fonts.ui_format(UiFont::Semibold(UiFontSize::S15));
    let _ = fonts.ui_format(UiFont::Mono(UiFontSize::S11));
}

#[test]
fn metrics_rebuild_for_new_dpi_snaps_to_device_pixels() {
    let mut fonts = FontSet::new(13.0, 96.0).expect("DirectWrite fonts");
    let at_100 = fonts.metrics();
    fonts.rebuild_terminal(13.0, 144.0).expect("rebuild");
    let at_150 = fonts.metrics();
    assert_eq!(at_100.cell_width, at_150.cell_width);
    let px = at_150.cell_height * 1.5;
    assert!(
        (px - px.round()).abs() < 1e-3,
        "cell height {px}px not pixel-snapped"
    );
}

#[test]
fn terminal_run_coalescing_is_pure() {
    let fg = Rgb::new(0xE6, 0xED, 0xF3);
    let bg = Rgb::new(0x0D, 0x11, 0x17);
    let sel = Rgb::new(0x21, 0x26, 0x2D);
    let mut row: Vec<TermCell> = "hello world"
        .chars()
        .map(|ch| TermCell {
            ch,
            ..TermCell::blank(fg, bg)
        })
        .collect();
    for cell in &mut row[0..5] {
        cell.bg = sel;
    }
    let bgs = background_runs(&row, bg);
    assert_eq!(bgs.len(), 1);
    assert_eq!((bgs[0].start, bgs[0].end), (0, 5));
    let fgs = foreground_runs(&row);
    assert_eq!(fgs.len(), 1);
    assert_eq!(fgs[0].text, "hello world");
}
