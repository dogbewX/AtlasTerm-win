# 07 — Direct Win32 ConPTY (`CreatePseudoConsole`) & Rich VT Cell Surface

**Goal:** Remove `portable-pty` completely in favor of direct Win32 Pseudo Console (`HPCON`) + Job Object APIs via Microsoft's official `windows` crate, and upgrade the in-process VT terminal model to expose full cell-level styling, scrollback navigation, text selection, Win32 clipboard access, and Win32 key encoding for native Direct2D/DirectWrite rendering.

**Depends on:** nothing.

---

## 1. Replace `portable-pty` with Direct Win32 ConPTY (`crates/atlasterm-win/src/conpty.rs`)

1. **Remove `portable-pty`** from the root `Cargo.toml` (`[workspace.dependencies]`) and `crates/atlasterm-win/Cargo.toml`.
2. **Implement ConPTY directly with `windows::Win32`:**
   - Create input and output anonymous pipes via `CreatePipe` (ensuring parent-owned handles are non-inheritable via `SetHandleInformation(..., HANDLE_FLAG_INHERIT, 0)` and child ends are passed to `CreatePseudoConsole`).
   - Create the pseudo console handle (`HPCON`) with `CreatePseudoConsole(COORD { X: cols, Y: rows }, hPipeInRead, hPipeOutWrite, 0)` and close the child pipe ends in the parent after `CreatePseudoConsole` succeeds.
   - Allocate and initialize `STARTUPINFOEXW` with `InitializeProcThreadAttributeList` and `UpdateProcThreadAttribute(..., PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, ...)`.
   - Build a UTF-16 environment block (`KEY=VALUE\0...\0\0`, sorted case-insensitively per Win32 convention) merging inherited env + `build_shell_env` + `ConPtyConfig.env`, format the command line with proper Windows `CommandLineToArgvW`-compatible quoting, and spawn via `CreateProcessW` with `EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT`.
   - Assign the spawned child `HANDLE` to a dedicated Win32 Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so closing/killing the pane or exiting `AtlasTerm.exe` never leaks orphaned console hosts or child trees.
   - Implement serialized `ResizePseudoConsole(hpcon, COORD { X, Y })`, `WriteFile` input writer, `ReadFile` output reader (`Read` impl), `GetExitCodeProcess` + `WaitForSingleObject` in `ConPtyWaiter::wait`, and deterministic `Drop` teardown (`ClosePseudoConsole` before closing output pipe so `ReadFile` unblocks cleanly with EOF).
3. **Preserve existing public types and tests** (`ConPtyConfig`, `ConPtySpawned`, `ConPtyHandle`, `ConPtyWaiter`, `ConPtySession::spawn`) so `pane_host.rs` and all existing ConPTY tests pass unchanged.

---

## 2. Rich VT Cell Snapshot, Scrollback & Selection (`crates/atlasterm-core/src/terminal/`)

1. **Cell & Viewport Snapshot (`surface.rs`):**
   - Configure `PaneHost`'s `vt100::Parser` with 5,000 lines of scrollback (`VT_SCROLLBACK_LINES = 5_000`).
   - Add pure types in `atlasterm-core::terminal`:
     - `CellAttrs` bitflags (`BOLD`, `ITALIC`, `UNDERLINE`, `INVERSE`, `DIM`, `WIDE`, `WIDE_CONTINUATION`).
     - `RenderCell { pub text: compact inline grapheme/char, pub fg: Rgb, pub bg: Rgb, pub attrs: CellAttrs }` resolving `vt100::Color::Default`, `Idx(0..=255)` (against the active `TerminalTheme`'s 16 ANSI colors + standard 6×6×6 color cube + 24-step grayscale ramp), and `Rgb(r, g, b)` (applying `INVERSE` swap and bold-bright / dim rules).
     - `CursorSnapshot { pub row: u16, pub col: u16, pub visible: bool }`.
     - `MouseCaptureState { pub mode: MouseTrackingMode, pub sgr_encoding: bool, pub alternate_screen: bool, pub bracketed_paste: bool }`.
     - `TerminalSurfaceSnapshot { pub rows: u16, pub cols: u16, pub cells: Vec<RenderCell>, pub cursor: CursorSnapshot, pub scrollback_offset: usize, pub title: String, pub mouse: MouseCaptureState, pub generation: u64 }`.
   - Implement `PaneHost::surface_snapshot(&self, theme: &TerminalTheme) -> TerminalSurfaceSnapshot` and `PaneHost::scroll_viewport(&self, delta_lines: isize)` (clamping `parser.screen().scrollback()` via `parser.set_scrollback(...)`, resetting to `0` on user keystroke when configured).
2. **Pure Terminal Selection Model (`selection.rs`):**
   - Support linear cell selection (`start: GridPos`, `end: GridPos` in scroll-invariant row coordinates), double-click word selection, triple-click full-row selection, `select_all`, `clear`, `contains(row, col)`, and `extract_text(&TerminalSurfaceSnapshot) -> String` (trimming trailing cell padding per row and joining unwrapped rows cleanly).
3. **Win32 Virtual-Key & Mouse VT Encoders (`input_encoder.rs`):**
   - Pure, unit-tested `encode_key_down(vk: u16, modifiers: KeyModifiers, app_cursor_mode: bool) -> Option<Vec<u8>>` covering arrows, Home/End, PageUp/PageDown, Insert/Delete, F1–F12, Tab / Shift+Tab (`\x1b[Z`), Backspace (`\x7f` / `\x08`), Enter (`\r`), Escape (`\x1b`), Ctrl+A..Z, Ctrl+Space, and Alt-prefixed chords (`\x1b` + key).
   - Pure `encode_mouse_event(...) -> Option<Vec<u8>>` for xterm `X10` / `VT200` / `ButtonEvent` / `AnyEvent` in both standard and SGR (`\x1b[<btn;col;rowM/m`) encodings.

---

## 3. Native Win32 Clipboard & Selection Buffer (`crates/atlasterm-win/src/clipboard.rs`)

1. Enable `Win32_System_DataExchange` and `Win32_System_Memory` on `windows` in `crates/atlasterm-win/Cargo.toml`.
2. Implement native Win32 system clipboard `read_text()` / `write_text(&str)` using `OpenClipboard`, `EmptyClipboard`, `GlobalAlloc(GMEM_MOVEABLE, ...)`, `GlobalLock`, `SetClipboardData(CF_UNICODETEXT, ...)`, `GetClipboardData(CF_UNICODETEXT)`, and `CloseClipboard` RAII guard.
3. Pair with an in-process thread-safe `SelectionBuffer` (`Arc<Mutex<String>>`) implementing X11-style copy-on-select and middle-click / `Alt+Shift+V` paste-selection parity.

---

## Acceptance & Verification

- `Cargo.toml` and `Cargo.lock` contain **zero** reference to `portable-pty`.
- Unit tests verify ConPTY shell spawn, I/O round-trip, resize, exit code propagation, Job Object child cleanup, 256-color/TrueColor/ANSI theme resolution, scrollback clamping, word/line/linear selection extraction, VT key/mouse encoding, and Win32 clipboard UTF-16 conversion.
- `pwsh -NoProfile -File scripts/check.ps1` passes with zero warnings.
