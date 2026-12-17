# AtlasTerm for Windows — Architecture & Phased Build Plan

This document is the architectural blueprint for **AtlasTerm-Win**, the Windows port of [AtlasTerm](https://github.com/dogbewX/AtlasTerm), built with **Rust + Tauri v2 + React/TypeScript + `xterm.js`**.

---

## 1. Tech Stack & Design Principles

| Layer | Technology | Rationale |
|---|---|---|
| **Core library (`atlasterm-core`)** | Pure Rust (`serde`, `rusqlite`, `regex`, `uuid`, `chrono`) | Direct counterpart to macOS `AtlasTermKit`; shared by both the desktop app and `atlas.exe`, unit-tested headlessly via `cargo test`. |
| **CLI (`atlas.exe`)** | Rust binary crate depending on `atlasterm-core` | ~2–4 MB standalone `.exe` with ~5 ms startup — critical for agent hooks (`claude`, `codex`, `copilot`) that invoke `atlas` on every session start. |
| **Windows OS layer (`atlasterm-win`)** | Rust (`windows`, direct Win32 ConPTY) | ConPTY pseudo-terminals (`CreatePseudoConsole` / `HPCON`), Win32 clipboard, Win32 process-tree snapshots, PEB command-line inspection, Windows Job Objects for process-tree stop, Named Pipes IPC, user `PATH` registration. |
| **Desktop shell (`atlasterm-app`)** | **Tauri v2** (Windows WebView2) | Lightweight native container (~10–15 MB installer), multi-window support (`Main`, `Sessions`, `Settings`), system tray, Windows Toast notifications, MSI/NSIS packaging, auto-update. |
| **Frontend UI (`ui/`)** | **React 19 + TypeScript + Vite** | Fast iteration for complex chrome: collapsible Sections sidebar, 2/3/4 layout grids, draggable splits, Inspector (`Info` + `Commands`), sortable Sessions/Commands tables, inline editors. |
| **Terminal renderer** | **`@xterm/xterm` + WebGL + Fit + Search + WebLinks addons** | Proven Windows/ConPTY terminal engine (same renderer pattern as Orca and VS Code) running inside a single WebView2 process for zero HWND/focus airspace bugs. |

---

## 2. High-Level Architecture

```mermaid
flowchart TB
    subgraph WebView["Tauri v2 WebView2 (React + TypeScript)"]
        UI["Shell UI: Sidebar · Tab Bar · Splits & Grids · Inspector · Sessions · Settings"]
        TM["TerminalManager (outside React state)\nxterm.js instances + LRU WebGL Pool (max 6)"]
        UI <--> TM
    end

    subgraph TauriBackend["Tauri Rust Backend (atlasterm-app)"]
        CMDS["Tauri Commands & Binary Event Channels\n(credit/ACK flow control)"]
        HOST["PaneHost Registry\nConPTY · CommandLogParser · VT Screen Shadow"]
        MON["AgentMonitor\nProcessTree + Hook State + Manifest Detector"]
        IPC["Local IPC Server\nNamed Pipe (NDJSON JSON-RPC + EventHub)"]
        WIN["Windows Integrations\nToast Notify · System Tray · Theme · Updater"]
    end

    subgraph Core["atlasterm-core (Pure Rust Crate)"]
        MODEL["SessionModel · SplitNode · Layout Grids · SidebarTree"]
        DETECT["AgentDetector · 17 JSON Manifests · Resume"]
        LOG["CommandLogParser (OSC 133/9133/7) · ANSIStripper · SecretRedactor"]
        DB["SessionRegistry · CommandLogStore · SavedCommandStore (SQLite WAL)"]
        ROUTER["APIRouter · WireCodec · CLIParser · CLIOutputFormatter"]
    end

    subgraph CLI["atlas.exe (Standalone Rust Binary)"]
        CLIENT["Named Pipe Client · Hook Stdin Mode · Offline SQLite Fallback"]
    end

    TM <-->|"PTY bytes (batched + ACK)\nKeystrokes · Resize"| CMDS
    UI <-->|"State snapshots & intents"| CMDS
    CMDS <--> HOST
    HOST --> LOG
    HOST --> MON
    MON --> DETECT
    CMDS --> MODEL
    MON --> DB
    IPC <--> ROUTER
    ROUTER <--> MODEL
    ROUTER <--> HOST
    ROUTER <--> DB
    CLIENT <-->|"NDJSON"| IPC
    CLIENT -.->|"When app closed"| DB
```

---

## 3. Repository Layout

```text
AtlasTerm-win/
├── Cargo.toml                     # Cargo workspace root
├── crates/
│   ├── atlasterm-core/            # Port of AtlasTermKit (pure Rust, no GUI)
│   │   ├── assets/
│   │   │   ├── manifests/         # 17 agent JSON manifests
│   │   │   └── shell-integration/ # PowerShell (5.1 + 7), Git Bash, WSL zsh/bash/fish
│   │   └── src/
│   │       ├── session/           # Session, Section/Workspace, Tab, Pane, SplitNode, Grid, Store
│   │       ├── agents/            # Manifests, AgentDetector, AgentMonitor, Resume, ProcessStop traits
│   │       ├── command_log/       # OSC 133/9133/7 parser, ANSIStripper, SecretRedactor, SelectionToCommand
│   │       ├── registry/          # SQLite WAL DB, Migrations v1..v5, Sessions, Commands, SavedCommands
│   │       ├── api/               # WireCodec, LineFramer, APIRouter, APIEventHub, CLIParser, Formatter
│   │       ├── integrations/      # Hook targets (Windows), CLI locator, PATH installer, ShellIntegration
│   │       ├── git/               # Branch probe, GitWorktrees (list/create/remove/status), MiniYAML, WorktreeBootstrap
│   │       ├── theme/             # Atlas Dark / Atlas Light + StatusPalette
│   │       └── update/            # versions.json parser & policy (Windows msi/exe field)
│   ├── atlasterm-win/             # Windows OS implementations of core traits
│   │   └── src/
│   │       ├── conpty.rs          # Raw Win32 CreatePseudoConsole spawn, resize, read/write, Job Object binding
│   │       ├── clipboard.rs       # Win32 CF_UNICODETEXT clipboard + selection buffer
│   │       ├── process_tree.rs    # Toolhelp32 + PEB cmdline/env snapshot + Windows shim unwrapping
│   │       ├── process_stop.rs    # Interrupt (\x03), Terminate & Force Kill via Job/tree walk
│   │       ├── pipe_server.rs     # Async Named Pipe server (\\.\pipe\atlasterm-<user>)
│   │       ├── pipe_client.rs     # Blocking Named Pipe client for atlas.exe
│   │       ├── git_runner.rs      # WindowsGitRunner: git.exe via CREATE_NO_WINDOW, GIT_TERMINAL_PROMPT=0
│   │       ├── worktree_fs.rs     # WindowsBootstrapFs: copy, symlink -> junction -> hardlink, safe unlink
│   │       ├── paths.rs           # %LOCALAPPDATA%\AtlasTerm, %USERPROFILE%, PATHEXT
│   │       └── path_install.rs    # HKCU\Environment PATH management + WM_SETTINGCHANGE
│   ├── atlas-cli/                 # Builds `atlas.exe`
│   └── atlasterm-app/             # Tauri v2 backend
│       ├── tauri.conf.json
│       ├── capabilities/
│       └── src/                   # AppState, Tauri commands, PaneHost, Tray, Notifications, Windows
├── ui/                            # React 19 + TypeScript + Vite frontend
│   ├── package.json
│   └── src/
│       ├── terminal/              # TerminalManager (outside React), WebGL pool, MouseRouter, PasteEncoder
│       ├── store/                 # Zustand store synced from Rust AppState snapshots/deltas
│       ├── shell/                 # Sidebar (Sections + Recent), TabBar, SplitTree, GridSlot, Inspector
│       ├── screens/               # SessionsWindow (Sessions + Commands), SettingsWindow, Sheets
│       └── keys/                  # Windows keyboard shortcut router
├── docs/                          # Architecture, build plan, spec mapping
└── resources/                     # Icon and branding assets
```

---

## 4. Key Windows Engineering Designs

### 4.1 Terminal Pipeline (ConPTY + `xterm.js`)
1. **Controller outside React:** `TerminalManager` holds `Map<PaneId, PaneTerminalController>` outside React's component tree. Moving a pane between tabs, splits, and grid slots simply reparents its DOM container—the ConPTY session and scrollback are never disrupted.
2. **WebGL Context Pool:** Maintain an **LRU pool of 6 active WebGL addons** (`@xterm/addon-webgl`); panes outside the top 6 fall back to the default Canvas renderer so 15+ open panes never exhaust WebView2 GPU contexts.
3. **IPC Flow Control & ConPTY Resize:**
   - Rust batches PTY output chunks (~4–8 ms / 32 KB) over Tauri binary channels with a per-pane in-flight byte budget (512 KB) and frontend ACK so noisy output never freezes the UI.
   - Resize calls (`ResizePseudoConsole`) are debounced (50 ms) and serialized per pane to prevent ConPTY full-screen redraw flicker.
4. **Screen Reading & Command Log in Rust (Zero UI Round-Trips):**
   - Raw ConPTY output passes directly through `CommandLogParser` in Rust before forwarding to the UI.
   - Maintain a lightweight headless VT buffer in Rust (`vt100` crate, synced with PTY size, 5,000-line scrollback) per pane so `AgentDetector`, `agent.read`, `pane.read`, and `pane.wait_for_output` work **even when a pane is hidden/unmounted**, with zero WebView round-trips.
   - `PaneHost::surface_snapshot` converts the VT shadow into a `TerminalSurfaceSnapshot` of resolved `RenderCell`s (`rows*cols`, cursor, mouse mode, `generation` bumped on output/scroll/resize); `PaneHost::scroll_viewport` moves the viewport through scrollback, clamped at both ends.

### 4.2 Windows Process Tree, Agent Detection & Stop Process
- **Process Tree (`process_tree.rs`):**
  - Snapshot processes via `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)` (500 ms TTL).
  - Read process command lines via `NtQueryInformationProcess(ProcessBasicInformation)` + PEB `RTL_USER_PROCESS_PARAMETERS` (cached by `(pid, creation_time)`).
  - **Windows-specific agent matching:**
    - Normalize `.exe`, `.cmd`, `.bat`, `.ps1` extensions and both `\` and `/` path separators.
    - Expand `interpreters` to include `node`, `bun`, `deno`, `python`, `python3`, `py`, `ruby`, `cmd`, `pwsh`, `powershell`, `sh`, `bash`, `wsl`.
    - Handle Windows npm shim chains (`powershell.exe` → `cmd.exe /d /s /c ... claude.cmd` → `node.exe ...\claude\cli.js`).
  - **Foreground detection without `tcgetpgrp`:** Walk descendants of the pane's shell PID; prefer active non-shell descendants.
- **Stop Process (`process_stop.rs`):**
  - **Interrupt (`Ctrl+Shift+.` / menu):** Write `\x03` into ConPTY input (never kills the shell).
  - **Terminate / Force Kill:** Walk all non-shell descendants of the pane's shell PID (plus any child Job Object for detached workers), exclude `pid <= 4`, the shell PID, and AtlasTerm itself, and terminate deepest-first via `TerminateProcess`. Report live counts using 500 ms / 10 s status-line polling.

### 4.3 Shells & Shell Integration
- **Supported Windows shells** (selectable in Settings, auto-detected in order):
  1. PowerShell 7+ (`pwsh.exe`) if installed
  2. Windows PowerShell 5.1 (`powershell.exe`)
  3. Git Bash (`bash.exe`) if installed
  4. WSL (`wsl.exe`)
  5. Command Prompt (`cmd.exe`)
- **PowerShell Integration Shim (`atlasterm.ps1`):**
  - Loaded via `-NoExit -Command "& '...\atlasterm.ps1'"` (skipping if `ATLASTERM_SHELL_INTEGRATION=1` is already set).
  - Emits the exact same escape protocol as macOS AtlasTerm:
    - `ESC ] 133;A ESC \` (prompt), `133;B` (input), `133;C` (command start), `133;D;<exit> ESC \` (command end)
    - `ESC ] 9133;cmd=<base64>:cwd=<base64> ESC \` (command + cwd payload)
    - `ESC ] 7;file://<host>/<url-encoded-path> ESC \` (live cwd tracking)
  - Git Bash and WSL reuse the `bash`/`zsh`/`fish` snippets in `crates/atlasterm-core/assets/shell-integration/` with Windows path-safe `OSC 7` decoding (`file:///C:/...` and `/c/...`).

### 4.4 Persistence, Paths & IPC
- **Data directory:** `%LOCALAPPDATA%\AtlasTerm\`
  - `session.json` + `session-snapshots/` + `session-backups/`
  - `sessions.db` (SQLite WAL, exact 5-migration schema parity: `agent_sessions`, `shell_commands`, `saved_commands`)
  - `config.json` (replaces macOS `UserDefaults` + bookmarks) + `config-backups/` (newest 3 corrupt copies)
  - `shell-integration/` (generated shims)
  - `bin\atlas.exe` (added to User `PATH` via `HKCU\Environment`)
- **`config.json` preferences** (`atlasterm-core::config`, snake_case keys on disk, over Tauri IPC and in the TS mirror; unknown keys are kept on save):
  - `eula_accepted_version`, `default_folder`, `default_shell_id`
  - `appearance` (`system`/`light`/`dark`), `terminal_theme` (`match` or a theme id), `font_family`, `font_size` (9–28)
  - `group_sessions_by_folder`, `name_new_sessions`, `shell_integration`, `log_command_output`, `command_output_limit_kb` (8/32/128), `session_history_days` (0/30/90/365)
  - `mouse` { `report_mouse_to_apps`, `copy_on_select`, `middle_click_paste`, `right_click`, `allow_app_clipboard_write`, `warn_on_multiline_paste` }
  - `update_automatically_check`, `update_skipped_version`, `update_last_check_unix`
  - `offered_integrations` (shared with the agent hook offer, `integrations::offer`), `agent_launch_overrides`
  - Ownership rule: `ConfigStore` re-reads the file from disk before every write (temp file + rename), so a key written by another writer between calls — for example `offered_integrations` from the integration offer — is never lost. Settings patches reject the Rust-owned keys `eula_accepted_version`, `offered_integrations`, `update_last_check_unix` and `agent_launch_overrides`; only their dedicated functions write them.
- **EULA gate:** the Atlas Suite End User License Agreement (`crates/atlasterm-core/assets/eula/atlas-suite-eula.md`, `EULA_VERSION = 1`) is shown on first launch before any shell spawns; until it is accepted `pane_spawn` fails with `license agreement not accepted`. Accepting stores `eula_accepted_version`; quitting exits without saving the session. Automated launches pass `--accept-eula` or set `ATLASTERM_ACCEPT_EULA=1`, which count as accepted for that process only and are never written to `config.json`. Tests never launch the GUI; they cover the gate through `atlasterm-core::eula` unit tests.
- **Update notice:** the app reads `https://raw.githubusercontent.com/dogbewX/AtlasSuite/main/versions.json` (at most 64 KB; 5 s after launch, then every 24 h, 1 h backoff after a failure, 404 = up to date) and uses `apps.atlasterm.windows` (`version`, `released`, `installer`, optional `zip`), falling back to flat `exe`/`msi`/`win_zip`; the mac `dmg` is never used. Download URLs must be `https://github.com/dogbewX/AtlasSuite/...`. A launch or manual check shows a dialog, a scheduled one the 28 pt banner. The app only opens the allow-listed URL in the browser and never downloads or installs updates itself. Releases are published with `scripts/sync-suite.ps1` ([RELEASING.md](RELEASING.md)).
- **Local IPC:** Windows Named Pipe `\\.\pipe\atlasterm-<username>` (configurable via `ATLASTERM_SOCKET`), carrying newline-delimited JSON-RPC + `events.subscribe` streaming.
- **Agent Hooks on Windows:**
  - Resolve `%USERPROFILE%` (and env overrides `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `COPILOT_HOME`).
  - Targets (`atlasterm-core::integrations`): `claude` (`settings.json`, `hooks.SessionStart`), `codex` (`hooks.json`, `hooks.SessionStart`), `antigravity` (`.gemini\config\hooks.json`, `atlasterm.PreInvocation`), `copilot` (`hooks\atlasterm.json`, `hooks.sessionStart`).
  - Every hook runs the installed copy `%LOCALAPPDATA%\AtlasTerm\bin\atlas.exe` directly, with no `/bin/sh` syntax. The `cmd.exe`/Git Bash form (used for `command` and Copilot's `bash` key):
    `"<atlas_path>" pane report-agent-session --agent <kind> --stdin-json --hook-marker atlasterm-integration:<kind>:v1`
  - Copilot's `powershell` key needs the call operator:
    `& "<atlas_path>" pane report-agent-session --agent <kind> --stdin-json --hook-marker atlasterm-integration:<kind>:v1`
  - `--hook-marker` identifies our entry for refresh and uninstall; `atlas.exe` ignores it. In hook mode `atlas.exe` exits `0` silently when `ATLASTERM_PANE` is unset and on any error, and reads at most 64 KB of stdin for 2 s.
  - Before the first edit of an existing agent config, the installer copies it once to `<file>.atlasterm-bak`; invalid JSON is left unchanged. `uninstall --restore-backup` copies the backup back.
  - First-launch offer: kinds already offered are kept in the `offered_integrations` array of `%LOCALAPPDATA%\AtlasTerm\config.json` (other keys are preserved). The main window's `Resume agent sessions later` modal lists detected agents without a hook, and can also add `atlas` to the user `PATH`.
  - On startup the app refreshes an outdated installed `atlas.exe` and rewrites stale hook commands in the background.
  - CLI (works with the GUI closed): `atlas integration status [--json]`, `atlas integration install <kind>|--detected [--yes] [--json]`, `atlas integration uninstall <kind> [--restore-backup] [--json]`.

### 4.5 Windows Keyboard Shortcut Map
Because Windows terminals consume `Ctrl+C`, `Ctrl+W`, `Ctrl+R`, `Ctrl+D`, etc., app chords use `Ctrl+Shift` / `Alt` / `Ctrl+Alt`:

| Action | macOS AtlasTerm | Windows Equivalent |
|---|---|---|
| New tab | `⌘T` | `Ctrl+Shift+T` |
| Close pane / Close tab | `⌘W` / `⇧⌘W` | `Ctrl+Shift+W` / `Ctrl+Alt+W` |
| Focus pane in direction | `⌥⌘← ↑ → ↓` | `Alt+← ↑ → ↓` |
| Next / previous tab | `⌃⇥` / `⇧⌃⇥` · `⌘1…9` | `Ctrl+Tab` / `Ctrl+Shift+Tab` · `Alt+1…9` |
| Next / previous section | `⌃⌘↓` / `⌃⌘↑` | `Ctrl+Alt+↓` / `Ctrl+Alt+↑` |
| Layout: 2 / 2 stacked / 3 / 4 | `⌥⌘2` / `⌥⇧⌘2` / `⌥⌘3` / `⌥⌘4` | `Ctrl+Alt+2` / `Ctrl+Alt+Shift+2` / `Ctrl+Alt+3` / `Ctrl+Alt+4` |
| Expand session | `⇧⌘↩` | `Ctrl+Shift+Enter` |
| Rename tab | `⇧⌘R` | `Ctrl+Shift+R` |
| Jump to next blocked agent | `⌥⌘B` | `Ctrl+Alt+B` |
| Toggle sidebar / inspector | `⌥⌘S` / `⌥⌘I` | `Ctrl+Alt+S` / `Ctrl+Alt+I` |
| Show commands (Inspector) | `⌥⌘C` | `Ctrl+Alt+C` |
| Save selection as command | `⌃⌘S` | `Ctrl+Shift+S` |
| New section / Open folder | `⌘N` / `⌘O` | `Ctrl+Shift+N` / `Ctrl+Shift+O` |
| New agent / New worktree | `⇧⌘N` / `⌥⌘N` | `Ctrl+Alt+N` / `Ctrl+Alt+G` |
| Sessions window | `⇧⌘S` | `Ctrl+Alt+H` |
| Settings | `⌘,` | `Ctrl+,` |
| Copy / Paste / Paste selection | `⌘C` / `⌘V` / `⇧⌘V` | `Ctrl+Shift+C` / `Ctrl+Shift+V` / `Alt+Shift+V` |
| Interrupt running process | `⌘.` | `Ctrl+Shift+.` |

### 4.6 Notifications & System Tray
- **Pure policy.** `atlasterm-core::notify` decides everything headlessly: `NotificationPolicy` (Blocked/Done transitions, seeding, delay up to 10 s, flip-back and focused-pane suppression, 10 s per-pane coalescing), `route` (style → in-app / system channels), `effective_sound` (prefs, per-agent mutes, env switch), the tray menu/tooltip model, the `[● N] AtlasTerm — <label>` window title and the toast XML.
- **Service loop.** `crates/atlasterm-app/src/notifications.rs` runs one 250 ms `NotificationService` loop. Each tick reads `SessionManager::snapshot()` (so detector ticks, `pane.report_agent` RPCs and UI focus changes all flow through one path), feeds the policy, flashes the taskbar for Blocked while the window is inactive, and re-applies the tray menu, tooltip and `main` window title only when they change. `notification.show` / `atlas notify` call the same service's `show`, skipping transition rules but honouring routing and sound gating.
- **Events.** In-app toasts arrive as `notification-toast` (`ToastPayload`, rendered by `ToastStack`). Tray menu actions that need the UI arrive as `tray-action` (`newAgent`, `openSettings`).
- **Windows integration.** Native toasts use WinRT on a dedicated MTA thread under AUMID `com.atlasterm.windows` (set with `SetCurrentProcessExplicitAppUserModelID`; dev runs without a registered AUMID fall back to a taskbar flash). Audio cues use `PlaySoundW` system aliases (`SystemExclamation` for blocked, `SystemAsterisk` for done); native toasts are silent so only one cue plays. Set `ATLASTERM_DISABLE_SOUND=1` to silence all cues.
- **Tray.** `src/tray.rs` owns the always-present tray icon. Left click jumps to the next blocked agent when the window is shown, otherwise restores it. With `keep_running_in_tray`, closing the main window hides it and panes keep running.

### 4.7 Native Rendering Engine (Win32 + Direct2D/DirectWrite) and `ui_kit`
Spec 08 adds a native rendering stack built only on Microsoft's `windows` crate (no third-party GUI or rendering crates). It is not yet wired into the Tauri app; the native shell (spec 09) consumes it. It is split in two layers:
- **`atlasterm-core::ui_kit` (pure Rust, headless-tested).** `UiPalette` (Atlas Dark/Light, built on `theme::Rgb`), `Rect`/`Insets`/`Point` layout helpers, `HitRegistry` (per-frame regions with cursor and tooltip; hover, press, click, double-click, right-click and drag resolution, last-registered wins), `HoldTracker` (3 s press-and-hold, injected time, cancels past 4 px), `TextInputState` (caret, word jump, selection, undo, injected `Clipboard`) and `ScrollState` (wheel clamping, thumb geometry and drag). No Win32, no clocks.
- **`atlasterm-win` (Windows only, `#[cfg(windows)]`).**
  - `d2d_window` — Per-Monitor-V2 DPI awareness (set once, `E_ACCESSDENIED` ignored), a blocking `GetMessageW` loop with no idle timers (0% CPU when idle), and `WindowWaker`: a `Send + Sync` handle that posts `WM_ATLAS_WAKE` (`WM_APP + 1`) at most once until the UI thread handles it (`WakeFlag` `AtomicBool`). It translates paint, size, DPI (`WM_DPICHANGED` resizes to the suggested rect, calls `SetDpi` and recomputes cell metrics), cursor (`CursorShape` → `IDC_*`), mouse (capture, `TME_LEAVE`), wheel, key/char, focus, timer, `WM_DROPFILES` and close messages into `WindowEvent`s for a host-supplied `WindowHandler`. The titlebar follows `AppsUseLightTheme` (refreshed on `WM_SETTINGCHANGE`) through `DWMWA_USE_IMMERSIVE_DARK_MODE`, unless the host overrides it. Window data lives in an `Rc` owned by `GWLP_USERDATA` (released in `WM_NCDESTROY`) with each `wnd_proc` frame holding its own clone, and handler/painter/state sit in separate `RefCell`s borrowed with `try_borrow*` and never across `DestroyWindow`, `SetWindowPos`, `DefWindowProcW` or handler callbacks, so re-entrant messages cannot alias or free live state; wakers stop posting once the window is destroyed.
  - `d2d_painter` — `ID2D1Factory1` + `ID2D1HwndRenderTarget` (recreated on `D2DERR_RECREATE_TARGET`), a packed-colour brush cache cleared with the target, `FontSet` (Cascadia Mono → Consolas → Courier New terminal stack with cell metrics from font-face design metrics, Segoe UI Variable Text → Segoe UI chrome formats at 11/12/13/15 regular and semibold, 11/12 mono badge), pixel-snapped primitives (`fill_rect`, `fill_rounded_rect`, `stroke_rect`, `stroke_dashed_rect`, `push_clip`/`pop_clip`, ellipsis-trimmed `draw_text_clipped`) and vector `IconKind` icons. `FontSet` needs no window, so metrics are smoke-tested headlessly.
  - `terminal_painter` — paints a `TermFrame` (its own cell-row type; the host adapts VT snapshots to it). Pure `background_runs` / `foreground_runs` coalesce cells per row; non-ASCII glyphs (box drawing, powerline, CJK) are drawn as their own runs pinned to `col * cell_width`. Also paints selection, URL-hover underline, the block cursor (filled and inverted when focused, 1 px outline when not) and a 4 px scrollback thumb.

---

## 5. Phased Build Plan

### Phase 1 — Workspace Scaffold + Vertical Slice (ConPTY + `xterm.js` Single Pane)
- Workspace crates (`atlasterm-core`, `atlasterm-win`, `atlas-cli`, `atlasterm-app`) and Vite/React/TypeScript frontend.
- `conpty.rs`: spawn `pwsh.exe` / `powershell.exe`, resize, I/O channels with backpressure, clean exit.
- `TerminalManager` outside React with `xterm.js` + WebGL pool + Fit addon + Atlas Dark/Light theme.
- **Done when:** Interactive PowerShell pane runs cleanly with resize, colors, copy/paste, and `cargo test` + `ui` build pass.

### Phase 2 — Core Domain Model, Persistence & Shell UI
- `Session`, Sections/Workspaces, `Tab`, `Pane`, `SplitNode`, 2/3/4 layout grids, `SidebarTree`, Windows-safe `GitProbe`, `SessionStore` (`session.json` + snapshots/backups), `DefaultFolder`.
- React shell UI: Toolbar, collapsible Sections Sidebar (worktree grouping, press-and-hold (3 s), Enter, or context-menu rename; name-on-create, drag-and-drop), Tab bar, draggable SplitTree, 2/3/4 empty-slot Grids, Windows keymap, Mouse preferences, multiline paste modal.
- **Done when:** Layout persists across restarts and all ported session/split/grid tests pass.

### Phase 3 — Agent Detection, Process Engine & Stop Process
- Windows `ProcessTree` (Toolhelp32 + PEB + `.exe`/`.cmd`/shim unwrapping) + headless `vt100` screen shadow per pane.
- 17 JSON manifests + `AgentDetector` + `AgentMonitor` + `AgentResume` + `explain`.
- `ProcessStop` (`Interrupt`, `Terminate`, `Force Kill` without killing the shell) + status-line progress feedback.
- Sidebar status dots, worst-first rollup, elapsed timers, Inspector `Info` tab, New Agent sheet, `Ctrl+Alt+B` jump-to-next-blocked.
- **Done when:** Ported screen fixtures pass and live Claude/Codex/Gemini detection & Stop Process work on Windows.

### Phase 4 — SQLite Registry, Command Log & Saved Commands
- SQLite WAL (`rusqlite`), Migrations v1–v5, `SessionRegistry`, `CommandLogStore`, `SavedCommandStore`.
- PowerShell 5.1 & 7 integration shim (`atlasterm.ps1`) + Git Bash/WSL support; `CommandLogParser`, `ANSIStripper`, `SecretRedactor`, `SelectionToCommand`.
- Inspector `Commands` tab (`Saved`, `Recent in this session`, global ranked searchable `History`), secondary **Sessions window** (`Sessions` + `Commands` tabs + slot pick mode), and Sidebar `Recent` panel.
- **Done when:** End-to-end command logging, saved commands, and session resume work in PowerShell and Git Bash.

### Phase 5 — Local IPC Server, `atlas.exe` CLI & Agent Hooks
- Named Pipe IPC server (`pipe_server.rs`) + full `APIRouter` RPC surface + `events.subscribe` streaming.
- `atlas.exe` (`CLIParser`, `CLIOutputFormatter`, offline `sessions.db` fallback, hook `--stdin-json` mode).
- Windows `AgentHookTargets` (Claude, Codex, Antigravity, Copilot), `AgentCLILocator`, `HKCU\Environment` `PATH` installer, first-launch integration offer sheet.
- **Done when:** `atlas server ping`, `atlas pane list/read/run`, `atlas agent wait`, `atlas commands`, and live hooks work from PowerShell and CMD.

### Phase 6 — Windows Native Polish, Settings, Packaging & Updates
- **Settings window** (`General`, `Mouse`, `Agents`, default shell selector, appearance `System`/`Light`/`Dark`).
- **Windows Toast notifications** (background/unfocused panes only, sounds, DND) + **System Tray** icon with blocked/done badge and quick jump menu.
- **Update Checker** (`versions.json` Windows installer field + launch dialog + update banner) and first-run **EULA gate**.
- Tauri NSIS/MSI installer bundling `AtlasTerm.exe` + `atlas.exe`.
- **Done when:** Clean Windows install/uninstall works, `atlas` is on `PATH` in a fresh shell, and full Rust + UI test suites are green.
