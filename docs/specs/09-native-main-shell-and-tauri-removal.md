# 09 — Native Win32 + Direct2D Main Shell & Complete Removal of Tauri, WebView2 & `ui/`

**Goal:** Switch `AtlasTerm.exe` (`crates/atlasterm-app`) entirely to the pure native Win32 + Direct2D/DirectWrite windowing shell—**completely deleting `ui/` (Node.js, npm, React, Vite, `xterm.js`), `tauri`, and `tauri-build`** so `AtlasTerm.exe` is a standalone, fast, ~4 MB native Windows executable with zero browser/WebView/localhost dependencies.

**Depends on:** `07-native-conpty-and-vt-surface.md`, `08-direct2d-directwrite-engine-and-ui-kit.md`.

---

## 1. Remove Tauri, WebView2 & the Entire `ui/` Directory

1. Delete the entire `ui/` directory (`package.json`, `package-lock.json`, `tsconfig.json`, `vite.config.ts`, `index.html`, `ui/src/**`).
2. Delete `crates/atlasterm-app/tauri.conf.json`, `crates/atlasterm-app/capabilities/`, and remove `tauri` and `tauri-build` from the root `Cargo.toml` and `crates/atlasterm-app/Cargo.toml` / `build.rs`.
3. Update `scripts/check.ps1` and `scripts/release.ps1` to be **100% pure Rust/Cargo**:
   - Remove all `npm` / `node` / `vite` / `vitest` invocations from `scripts/check.ps1` and `scripts/release.ps1`.
   - `scripts/check.ps1`: runs `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` (or `cargo check --workspace --all-targets` when `-Quick` is passed).
   - `scripts/release.ps1`: builds `cargo build --release -p atlasterm-app -p atlas-cli` — producing a true self-contained native `AtlasTerm.exe` + `atlas.exe` that launches immediately with **zero** web server, WebView2, or external assets!

---

## 2. Native Win32 System Tray, Menu Bar & `NativeUiSink`

1. **Replace `TauriUiSink` with `NativeUiSink` (`crates/atlasterm-app/src/api_host.rs`):**
   - Implement `UiEventSink` using `WindowWaker` (`PostMessageW(hwnd, WM_ATLAS_WAKE, ...)`) so `ApiHost` Named Pipe mutations, `PaneHost` ConPTY output frames, `CommandLogSink` events, `AgentMonitorService` state updates, `NotificationService` toasts/tray updates, and `UpdateService` banners wake the native Win32 window immediately.
   - Connect `PaneHost` output notifications directly to `WindowWaker` (removing Tauri IPC `Channel` serialization overhead completely — Direct2D reads `PaneHost::surface_snapshot` straight from in-process memory!).
2. **Native Win32 Menu Bar (`HMENU`) & Popup Context Menus (`crates/atlasterm-win/src/menus.rs`):**
   - Build native Win32 top-level menu bar (`CreateMenu` / `AppendMenuW` / `SetMenu`):
     - **File:** New Session (`Ctrl+Shift+T`), New Agent… (`Ctrl+Alt+N`), New Worktree… (`Ctrl+Alt+G`), New Section… (`Ctrl+Shift+N`), Open Folder… (`Ctrl+Shift+O`), Close Pane (`Ctrl+Shift+W`), Close Tab (`Ctrl+Alt+W`), Exit.
     - **Edit:** Copy (`Ctrl+Shift+C`), Paste (`Ctrl+Shift+V`), Paste Selection (`Alt+Shift+V`), Save Selection as Command… (`Ctrl+Shift+S`), Select All, Clear Scrollback, Settings… (`Ctrl+,`).
     - **View:** Toggle Sidebar (`Ctrl+Alt+S`), Toggle Inspector (`Ctrl+Alt+I`), Show Commands (`Ctrl+Alt+C`), Sessions Window (`Ctrl+Alt+H`), Appearance ▸ (`System`, `Light`, `Dark`).
     - **Section:** Next Section (`Ctrl+Alt+Down`), Previous Section (`Ctrl+Alt+Up`), Rename Section…, Set Default Folder…, Reveal in Explorer, Remove Section….
     - **Shell:** Layout ▸ (`2 Side by Side` `Ctrl+Alt+2`, `2 Stacked` `Ctrl+Alt+Shift+2`, `3 Columns` `Ctrl+Alt+3`, `4 Grid` `Ctrl+Alt+4`, `Expand Session` `Ctrl+Shift+Enter`), Jump to Next Blocked Agent (`Ctrl+Alt+B`), Stop Process ▸ (`Interrupt` `Ctrl+Shift+.`, `Terminate`, `Force Kill` — dynamically labeled with foreground process count).
     - **Help:** Check for Updates…, About AtlasTerm.
   - Native Win32 right-click popup menus (`CreatePopupMenu` + `TrackPopupMenuEx`) for Terminal panes, Tabs, Sidebar Sections, Sidebar Sessions/Layouts, and Saved/History command rows.
3. **Native Win32 System Tray (`crates/atlasterm-win/src/tray.rs`):**
   - Implement `Shell_NotifyIconW` (`NIM_ADD`, `NIM_MODIFY`, `NIM_DELETE`) handling tray callback messages (`WM_APP + 2`) for left-click (`tray_left_click`: restore or jump to next blocked) and right-click (`build_tray_menu(&session)` rendered as a native `HMENU` via `SetForegroundWindow` + `TrackPopupMenuEx`).
   - Honour `AppConfig.keep_running_in_tray`: when `true`, `WM_CLOSE` on the main window hides the window (`ShowWindow(SW_HIDE)`) while `Quit AtlasTerm` exits cleanly (`graceful_shutdown`).

---

## 3. Full 3-Column Direct2D Main Window Shell (`crates/atlasterm-app/src/shell_window.rs`)

Render and handle full mouse + keyboard interaction for the entire main window:
1. **Windows Shortcut Router (`keymap.rs`):** Port the complete Windows shortcut table from `docs/ARCHITECTURE.md` §4.5 in pure Rust (`Ctrl+Shift+*`, `Ctrl+Alt+*`, `Alt+Arrows`, `Alt+1..9`, `Ctrl+Tab` / `Ctrl+Shift+Tab`, `Ctrl+,`), forwarding all unhandled keys and `Ctrl+C`/`Ctrl+W`/`Ctrl+R`/`Ctrl+D`/`Ctrl+Z` straight to the focused pane's ConPTY via `Win32InputEncoder`.
2. **28pt `UpdateBanner`** above the tab bar when `UpdateService` reports an available release (`Download` opens browser via `atlasterm_win::shell_ui::open_url`; `×` dismisses for session).
3. **44pt `Toolbar`:** Sidebar toggle, `+` New Session + shell profile dropdown, `2 · 2 stacked · 3 · 4` layout group, Expand button, `● N blocked` accent capsule (click jumps to next blocked), Settings button, Inspector toggle.
4. **Resizable 220pt `Sidebar`:**
   - **Sections tree:** repo disclosure groups for worktrees, rolled-up status dot, folder/repo/worktree glyph, section name, right-aligned `● N` blocked pill, session count, **3-second press-and-hold progressive tint-fill inline rename** (never double-click!), name-on-create inline selection, drag-and-drop tab rows onto sections, Explorer folder drag-and-drop (`WM_DROPFILES`), and missing-default-folder footer notice.
   - **Resizable `Recent` bottom panel:** 5 most recent ended resumable sessions (click resumes, *Show all…* opens `Sessions` window).
5. **Center `TabBar` + `SplitTree` & `2/3/4` Layout-First Grids:**
   - Custom tab strip with status dots, double-click / `Ctrl+Shift+R` inline tab rename, `+` tab button, `×` close.
   - Recursive draggable binary splits (`Horizontal` / `Vertical`) + `2 / 2-stacked / 3 / 4` Layout-First Grid slots (dashed 1px empty slots with `Slot N`, *Open session*, *New session…*, and *Past session…* triggers; pane header with `⊞ <title> · slot n/N` and *Move to tab* button; 1px accent border on focused pane; auto-spawning `PaneHost` ConPTY sessions for active panes once `eula_ok()` and default folder prompt is resolved).
6. **Resizable 300pt `Inspector` (`Info` & `Commands` segmented tabs):**
   - **`Info` tab:** Collapsible `AGENT` (kind, state, matched regex/reason from `explain`, elapsed, PID, command line), `SECTION` (name, folder, live git branch / ahead / behind / dirty count, bootstrap summary), `HISTORY` (short ref, resumed count, *Show in Sessions*), and `ACTIONS` (`Focus`, `Send Enter`, `Send y`, `Stop Process ▸`, `Resume`, `Remove Worktree…`).
   - **`Commands` tab:** Strictly ordered **`SAVED`** (count chips, `+`, inline card editor for Name / Text / `Session · Section · All` scope, ▶ click insert / `Ctrl+Click` run, trailing filled bookmark remove button, `Backspace`/`Delete` on focused row with 10s `Ctrl+Z` Undo) → **`RECENT IN THIS SESSION`** (last 20 unique commands, click to run, bookmark toggle) → **`HISTORY`** (global ranked unique commands from Migration v5, `×N` count chip, search box, ☆/★ toggle, click to expand captured output, double-click insert / `Ctrl`+double-click run, *Show all*).
7. **Status Bar & In-App `ToastStack`:**
   - Bottom status bar showing current section/cwd, saved-command insert/undo notices, and live 10s `Stop Process` countdown / `> 3 processes` Force Kill inline confirmation.
   - Bottom-right stackable `ToastStack` (up to 3 active toasts from `NotificationService`, auto-dismiss 5s, click focuses target pane).

---

## Acceptance & Verification

- `ui/` directory is completely gone; `Cargo.toml` and `Cargo.lock` have **zero** `tauri`, `tauri-build`, `wry`, or `webview2-com` crates.
- Unit tests in `atlasterm-app` verify the Rust Windows shortcut router, main shell view-model/layout hit regions, menu command dispatch, and `NativeUiSink` wiring without opening visible windows during `cargo test`.
- `pwsh -NoProfile -File scripts/check.ps1` passes cleanly in pure Rust.
