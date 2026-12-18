# Specifications (`AtlasTerm-win` — Pure Native Windows Edition)

One spec per `aiFactory` job. Reference macOS source and specs live read-only at `C:\workspaces\AtlasTerm`.

## Milestone 1: Pure Native Backend & Parity Engine (Merged: `01`–`06`)
Specs `01` through `06` built the complete headless Rust domain (`atlasterm-core`), Win32 OS integrations (`atlasterm-win`), Named Pipe RPC server, standalone `atlas.exe` CLI, bundled agent hooks, `config.json`, EULA gate logic, `AtlasSuite` update checker, notification policy, and managed git worktrees.

## Milestone 2: 100% Pure Native Win32 + Direct2D + DirectWrite Desktop App (`07`–`11`)
Eliminates `tauri`, `WebView2`, `portable-pty`, Node.js/npm, React, Vite, and `xterm.js` (`ui/`) completely, replacing them with a fast, lightweight (~4 MB), zero-third-party-UI-framework native Windows application rendered directly with **Win32 + Direct2D + DirectWrite** via Microsoft's official `windows` crate.

```text
07-native-conpty-and-vt-surface ────────────┐
                                            ├──► 09-native-main-shell-and-tauri-removal ──► 10-native-sessions-settings-and-modals ──► 11-native-polish-docs-and-release-packaging
08-direct2d-directwrite-engine-and-ui-kit ──┘
```

| Spec | Scope |
|---|---|
| `07-native-conpty-and-vt-surface.md` | Direct Win32 `CreatePseudoConsole` (`HPCON`) + Job Objects (removing `portable-pty`), 5,000-line rich VT `RenderCell` surface snapshot, pure selection model, Win32 key/mouse VT encoders, native Win32 clipboard + X11 selection buffer |
| `08-direct2d-directwrite-engine-and-ui-kit.md` | Per-Monitor-V2 DPI Win32 window host (`0%` idle CPU event-driven message loop), Direct2D + DirectWrite ClearType renderer, pure-Rust `ui_kit` (`UiPalette`, `HitRegistry`, `HoldTracker`, `TextInputState`, `ScrollState`), high-FPS Direct2D terminal cell painter |
| `09-native-main-shell-and-tauri-removal.md` | Complete 3-column Direct2D main shell (`UpdateBanner`, `Toolbar`, `Sidebar` with 3s press-and-hold rename & `Recent`, `TabBar`, `SplitTree` & `2/3/4` grids, `Inspector` `Info` + `Commands`, `ToastStack`), native Win32 `HMENU` menu bar & `Shell_NotifyIconW` system tray, **deletion of `ui/`, `tauri`, and `tauri-build`**, pure-Cargo `scripts/check.ps1` & `scripts/release.ps1` |
| `10-native-sessions-settings-and-modals.md` | **Done.** Native blocking `LicenseGate` (Atlas Suite EULA), `DefaultFolder` & `IntegrationOffer` modals, `New/Remove Section`, `New Agent`, `New/Remove Worktree`, `Multiline Paste` & `OSC 52` prompts, dedicated native Win32 + Direct2D `Sessions` (`Ctrl+Alt+H`) and `Settings` (`Ctrl+,`) windows. Implemented by `atlasterm_core::{modals, sessions_view, settings_view}` and `atlasterm-app::{modal_layer, sessions_window, settings_window}`; inventory in `docs/ARCHITECTURE.md` §4.9 |
| `11-native-polish-docs-and-release-packaging.md` | **Done.** Win32 `IMM32` IME cursor positioning (`atlasterm-win::ime`), multi-monitor `WINDOWPLACEMENT` persistence (`AppConfig.window_placement`, `atlasterm-win::window_placement`), embedded Win32 `.ico` & PerMonitorV2 DPI manifest (`atlasterm-app/build.rs`), native-only docs and release binary size / DLL-import verification; see `docs/ARCHITECTURE.md` §4.8 and `docs/RELEASING.md` |
