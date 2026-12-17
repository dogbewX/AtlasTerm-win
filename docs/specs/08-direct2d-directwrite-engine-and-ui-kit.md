# 08 — Pure Win32 + Direct2D + DirectWrite Rendering Engine & Native UI Kit

**Goal:** Build a lightweight, zero-third-party-framework hardware-accelerated rendering and UI primitive engine on top of **Win32 + Direct2D + DirectWrite** (via Microsoft's official `windows` crate) capable of rendering 120+ FPS ClearType terminal panes and AtlasKit-themed chrome (`Toolbar`, `Sidebar`, `TabBar`, `Splits/Grids`, `Inspector`, tables, text inputs, and modals) with 0% idle CPU.

**Depends on:** nothing.

---

## 1. `windows` Crate Features (`crates/atlasterm-win/Cargo.toml`)

Add the built-in Windows OS graphics and windowing modules to `windows = "0.58"` (no third-party GUI crates!):
- `Win32_Graphics_Direct2D`, `Win32_Graphics_Direct2D_Common`
- `Win32_Graphics_DirectWrite`
- `Win32_Graphics_Dxgi_Common`
- `Win32_Graphics_Dwm`
- `Win32_Graphics_Gdi`
- `Win32_UI_HiDpi`
- `Win32_UI_Input_KeyboardAndMouse`, `Win32_UI_Input_Ime`
- `Win32_UI_Controls`

---

## 2. Win32 Window Host & Direct2D / DirectWrite Context (`crates/atlasterm-win/src/d2d_window.rs`)

1. **Per-Monitor DPI v2 & DWM Chrome:**
   - Call `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)` once at startup (ignoring `E_ACCESSDENIED` if already set by manifest).
   - Handle `WM_DPICHANGED` by resizing the `HWND` to the suggested rect (`lParam`), updating the Direct2D render target DPI (`SetDpi`), and recomputing font cell metrics seamlessly.
   - Apply Windows 11 dark/light titlebar attribute via `DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, ...)` whenever the effective theme (`Atlas Dark` vs `Atlas Light`) changes; detect Windows system dark/light preference from `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme` and `WM_SETTINGCHANGE`.
2. **Event-Driven 0% Idle CPU Message Loop:**
   - Standard Win32 `GetMessageW` blocking message loop (uses **0% CPU and 0% GPU** when nothing changes!).
   - Define `pub const WM_ATLAS_WAKE: u32 = WM_APP + 1;` with a thread-safe `WindowWaker(isize)` calling `PostMessageW(hwnd, WM_ATLAS_WAKE, 0, 0)` (coalesced via an `AtomicBool` `wake_pending` flag so bursts of PTY chunks post at most one wake message per frame!).
   - Handle `WM_PAINT`, `WM_SIZE`, `WM_ERASEBKGND` (return `1` to prevent GDI flicker), `WM_SETCURSOR` (arrow, I-beam over terminal/inputs, horizontal/vertical resize cursors over splitters, hand over buttons/links), mouse buttons (`L/M/R` down/up/double-click, `SetCapture`/`ReleaseCapture` during drags), `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL`, `WM_MOUSEMOVE` + `TrackMouseEvent(TME_LEAVE)`, `WM_KEYDOWN` / `WM_SYSKEYDOWN` / `WM_CHAR`, `WM_SETFOCUS` / `WM_KILLFOCUS`, `WM_TIMER` (1 Hz elapsed-timer tick when agents are active + press-and-hold timer), `WM_DROPFILES` (`DragAcceptFiles` for dropping folders from Explorer onto the sidebar!), and `WM_CLOSE` / `WM_DESTROY`.
3. **Direct2D & DirectWrite Resource Manager (`d2d_painter.rs`):**
   - `ID2D1Factory1` (`D2D1_FACTORY_TYPE_SINGLE_THREADED`) + `ID2D1HwndRenderTarget` (`D2D1_PRESENT_OPTIONS_NONE` for vsync-paced tear-free frames; automatic recreation on `D2DERR_RECREATE_TARGET`).
   - `IDWriteFactory` creating:
     - Monospace terminal font stack (`Cascadia Mono` → `Consolas` → `Courier New` fallback via DirectWrite system font collection) with exact cell `advance_width`, `line_height`, and `baseline` extracted from `IDWriteFontFace::GetDesignGlyphMetrics`, rendered with `D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE`.
     - Proportional UI chrome font (`Segoe UI Variable Text` / `Segoe UI`, sizes 11/12/13/15 pt, regular & semibold) + monospaced UI badge/code font (11/12 pt).
   - Cached solid-color brush table (`HashMap<u32, ID2D1SolidColorBrush>`) cleared automatically on render-target recreation.
   - Crisp pixel-snapped primitive helpers: `fill_rect`, `fill_rounded_rect`, `stroke_rect` (0.5 px offset for razor-sharp 1 px hairline borders), `stroke_dashed_rect` (for empty grid slots), `push_clip` / `pop_clip`, `draw_text_clipped` (ellipsis truncation via `IDWriteInlineObject` trimming sign), and vector icon paths (`IconKind`: Sidebar, Inspector, Plus, Close, ChevronRight, ChevronDown, Folder, Repo, Worktree, Terminal, Grid2, Grid2Stacked, Grid3, Grid4, Expand, Play, BookmarkOutline, BookmarkFilled, Search, Settings, Check, Warning).

---

## 3. Pure-Rust Layout, Hit-Testing & Widget Primitives (`crates/atlasterm-core/src/ui_kit/`)

Keep layout math, theme palettes, hit-testing, and text-input editing **100% pure Rust in `atlasterm-core::ui_kit`** (no Win32 `HWND` needed!) so every widget interaction is unit-tested via `cargo test`:
1. **`UiPalette`:** Exact `Atlas Dark` (`#0D1117` canvas, `#161B22` panel, `#21262D` elevated/hover, `#30363D` border, `#E6EDF3` text, `#8B949E` muted, `#F5A524` blocked, `#3FB950` done, `#58A6FF` working) and `Atlas Light` (`#FFFFFF` canvas, `#F6F8FA` panel, `#EAEEF2` hover, `#D0D7DE` border, `#1F2328` text, `#656D76` muted, `#9A6700` blocked, `#1A7F37` done, `#0969DA` working).
2. **`HitRegistry` & `Rect` Layout Helpers:** Register interactive regions (`HitId`, `Rect`, `CursorShape`, optional tooltip) during each frame's layout pass; resolve hover, active press, click, double-click, right-click, drag delta, and 3-second press-and-hold progress (`HoldTracker`) deterministically.
3. **`TextInputState`:** Pure single-line & multi-line editable text model supporting caret movement (Left/Right/Up/Down/Home/End, Ctrl+word jump), Shift-selection, `Ctrl+A`, `Ctrl+C`/`X`/`V`, `Ctrl+Z` undo, mouse click/drag caret placement, horizontal/vertical scroll offset, `Enter` commit, and `Escape` cancel.
4. **`ScrollState`:** Pixel-accurate virtualized scroll container with thumb drag and wheel clamping.

---

## 4. Direct2D Terminal Grid Renderer (`crates/atlasterm-win/src/terminal_painter.rs`)

Given a `Rect` and a `TerminalSurfaceSnapshot` (or cell row iterator):
1. Coalesce adjacent background cells sharing the same `Rgb` into single `FillRectangle` calls per row.
2. Paint selection highlight spans (`theme.selection` translucent/solid brush) and URL hover underline.
3. Coalesce adjacent foreground cells sharing `(fg, bold, italic)` into row runs drawn via `DrawText` / `DrawGlyphRun` pinned to exact `col * cell_width` grid coordinates so box-drawing (`─│┌┐└┘├┤┬┴┼`), powerline symbols, and wide CJK glyphs never drift off the column grid.
4. Paint the steady block cursor (inverting underlying cell character when focused, hollow 1 px outline rectangle when pane is unfocused) and subtle 4 px scrollback scrollbar thumb when scrolled up.

---

## Acceptance & Verification

- Comprehensive headless unit tests in `atlasterm-core::ui_kit` cover `UiPalette`, `Rect` splitting/padding, `HitRegistry` (hover, click, drag, 3 s `HoldTracker` cancellation on >4 px movement), `TextInputState` (editing, selection, clipboard ops, undo), and `ScrollState`.
- Windows smoke test verifies DirectWrite font metrics calculation (`cell_width > 0`, `cell_height > 0`) without opening a visible window (`WS_VISIBLE` never used in tests!).
- `pwsh -NoProfile -File scripts/check.ps1` passes with zero warnings.
