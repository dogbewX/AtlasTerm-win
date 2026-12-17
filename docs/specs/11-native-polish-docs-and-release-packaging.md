# 11 — Native IME, Window Placement, Win32 Executable Resources, Docs & Release Packaging

**Goal:** Complete final native Windows polish—Win32 `IMM32` IME composition positioning, multi-monitor window placement persistence, embedded Win32 `.ico` & Per-Monitor-V2 DPI application manifest, documentation updates reflecting the zero-WebView/zero-Node architecture, and verified standalone release packaging (`AtlasTerm.exe` + `atlas.exe` + Inno Setup installer).

**Depends on:** `10-native-sessions-settings-and-modals.md`.

---

## 1. Win32 IME, Multi-Monitor Window Placement & Executable Manifest

1. **IMM32 IME Composition Positioning (`crates/atlasterm-win/src/ime.rs`):**
   - Handle `WM_IME_STARTCOMPOSITION`, `WM_IME_COMPOSITION` (`GCS_RESULTSTR` forwarded as UTF-8 bytes to the focused ConPTY pane), and position the OS IME candidate popup directly at the active terminal pane's pixel cursor coordinates via `ImmGetContext` / `ImmSetCompositionWindow(CFS_POINT)` / `ImmReleaseContext`.
2. **Window Geometry Persistence:**
   - Persist main window `WindowPlacementConfig { x, y, width, height, maximized }` in `AppConfig` (`config.json`) on clean move/resize/close, validating on startup with `MonitorFromRect(..., MONITOR_DEFAULTTONULL)` so an unplugged external monitor safely falls back to the primary monitor work area (`SystemParametersInfoW(SPI_GETWORKAREA)`).
3. **Embedded Win32 Icon & Per-Monitor-V2 DPI Application Manifest (`crates/atlasterm-app/build.rs`):**
   - Embed `icon.ico` and a native Win32 `.manifest` declaring `<dpiAwareness>PerMonitorV2</dpiAwareness>`, Windows 10/11 `<supportedOS>` GUIDs (needed for accurate Win32 version/DWM dark mode behavior), and Common Controls v6 (`Microsoft.Windows.Common-Controls` `6.0.0.0`) into `AtlasTerm.exe` at build time using `rc.exe` (via `embed-resource` or direct SDK `rc.exe` invocation in `build.rs` — **no `tauri-build`**).

---

## 2. Clean Up Legacy Artifacts, Docs & Installer

1. Remove any leftover Tauri/WebView icons/configs or dead `pty_protocol.rs` framing code that existed solely for WebView IPC.
2. Update `installer/AtlasTerm.iss` and `scripts/release.ps1` so they package the pure native `AtlasTerm.exe` + `atlas.exe` cleanly (removing any WebView2 Runtime checks or references) and verify binary size and zero external DLL dependencies (only standard Windows system DLLs: `kernel32`, `user32`, `gdi32`, `d2d1`, `dwrite`, `dwmapi`, `shell32`, `ole32`, `winhttp`, `advapi32`, `imm32`, `ntdll`).
3. Update `README.md`, `AGENTS.md`, `docs/ARCHITECTURE.md`, and `docs/SPEC-MAPPING.md`:
   - Document the **100% Pure Native Rust + Win32 + Direct2D + DirectWrite** architecture.
   - Remove Node.js, npm, WebView2, Tauri, Vite, React, and `xterm.js` from Prerequisites, Architecture diagrams, and Workspace layout (only Rust + MSVC Build Tools are required to build from source; **zero** runtime prerequisites on Windows 10 1809+ / Windows 11!).

---

## Acceptance & Verification

- Unit tests cover `WindowPlacementConfig` off-screen monitor clamping, IME UTF-16 surrogate-pair to UTF-8 conversion, and resource/manifest build verification.
- `pwsh -NoProfile -File scripts/check.ps1` passes with zero warnings.
- `pwsh -NoProfile -File scripts/release.ps1 -SkipPublish -SkipInstaller` succeeds and produces `dist/AtlasTerm-<version>-win-x64.zip` containing standalone native `AtlasTerm.exe` and `atlas.exe`.
