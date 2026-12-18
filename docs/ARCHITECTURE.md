# AtlasTerm for Windows — Architecture & Phased Build Plan

This document is the architectural blueprint for **AtlasTerm-Win**, the Windows port of [AtlasTerm](https://github.com/dogbewX/AtlasTerm), built as a pure **Rust + Win32 + Direct2D/DirectWrite** workspace (Microsoft `windows` crate only, no WebView).

---

## 1. Tech Stack & Design Principles

| Layer | Technology | Rationale |
|---|---|---|
| **Core library (`atlasterm-core`)** | Pure Rust (`serde`, `rusqlite`, `regex`, `uuid`, `chrono`) | Direct counterpart to macOS `AtlasTermKit`; shared by both the desktop app and `atlas.exe`, unit-tested headlessly via `cargo test`. |
| **CLI (`atlas.exe`)** | Rust binary crate depending on `atlasterm-core` | ~2–4 MB standalone `.exe` with ~5 ms startup — critical for agent hooks (`claude`, `codex`, `copilot`) that invoke `atlas` on every session start. |
| **Windows OS layer (`atlasterm-win`)** | Rust (`windows`, direct Win32 ConPTY) | ConPTY pseudo-terminals (`CreatePseudoConsole` / `HPCON`), Win32 clipboard, Win32 process-tree snapshots, PEB command-line inspection, Windows Job Objects for process-tree stop, Named Pipes IPC, user `PATH` registration. |
| **Desktop shell (`atlasterm-app`)** | **Native Win32 + Direct2D/DirectWrite** (`windows` crate) | `AtlasTerm.exe` runs one Win32 message loop and a 3-column Direct2D main window (UpdateBanner, Toolbar, Sidebar + Recent, TabBar, SplitTree & 2/3/4 grids, Inspector, ToastStack), native `HMENU` menu bar and context menus, `Shell_NotifyIconW` tray, Windows Toast notifications. No WebView, localhost server or external assets. |
| **Shell model (`atlasterm-app`)** | Pure Rust `keymap`, `shell_layout`, `shell_model` | Hit-region geometry, view-model state and the Windows shortcut router are plain Rust, unit-tested without an `HWND`. |
| **Terminal renderer** | **`atlasterm-win::terminal_painter`** over `PaneHost::surface_snapshot` | Rust owns the VT state (`vt100`); the shell paints each pane's resolved cells directly with Direct2D/DirectWrite, so hidden panes cost nothing and no bytes cross a process boundary. |

---

## 2. High-Level Architecture

```mermaid
flowchart TB
    subgraph Shell["Native Shell (atlasterm-app, Win32 + Direct2D)"]
        UI["ShellWindow: Sidebar · Tab Bar · Splits & Grids · Inspector · Toasts\nHMENU menus · Tray · Keymap"]
        TM["terminal_painter\nPaneHost::surface_snapshot to Direct2D cells"]
        UI <--> TM
    end

    subgraph AppServices["App Services (atlasterm-app)"]
        CMDS["In-process service calls\nNativeUiSink + WindowWaker (WM_ATLAS_WAKE)"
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

    TM <-->|"Surface snapshots\nKeystrokes (Win32InputEncoder) · Resize"| CMDS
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
│       ├── ime.rs             # IMM32: IME popup at the pane cursor, GCS_RESULTSTR -> UTF-8
│       ├── window_placement.rs # GetWindowPlacement / MonitorFromRect / SetWindowPlacement
│   │       ├── paths.rs           # %LOCALAPPDATA%\AtlasTerm, %USERPROFILE%, PATHEXT
│   │       └── path_install.rs    # HKCU\Environment PATH management + WM_SETTINGCHANGE
│   ├── atlas-cli/                 # Builds `atlas.exe`
│   └── atlasterm-app/             # AtlasTerm.exe: native Win32 + Direct2D shell
│       ├── build.rs               # rc.exe (embed-resource): AtlasTerm.rc -> icon + application manifest
│       ├── AtlasTerm.rc           # 1 ICON icons/icon.ico, 1 RT_MANIFEST AtlasTerm.manifest
│       ├── AtlasTerm.manifest     # PerMonitorV2, Windows 10/11 supportedOS, Common Controls v6
│       ├── icons/icon.ico         # Application / installer icon
│       └── src/                   # main.rs message loop, shell_window/shell_layout/shell_model, keymap,
│                                  # modal_layer, sessions_window, settings_window,
│                                  # PaneHost + pane_events (credit/ACK), services, NativeUiSink,
│                                  # tray wiring, notifications
├── docs/                          # Architecture, build plan, spec mapping, releasing
├── installer/AtlasTerm.iss        # Inno Setup 6 per-user installer (AtlasTerm.exe + atlas.exe)
├── scripts/                       # check.ps1, release.ps1, sync-suite.ps1
└── resources/                     # Icon source art (icon.svg)
```

---

## 4. Key Windows Engineering Designs

### 4.1 Terminal Pipeline (ConPTY + native renderer)
1. **Panes live in `PaneHost`, not in the view:** each pane's ConPTY, VT shadow and scrollback are owned by `PaneHost`. The shell only lays out rectangles, so moving a pane between tabs, splits, and grid slots never disrupts the ConPTY session.
2. **Paint on demand:** the shell paints only visible panes from `PaneHost::surface_snapshot`; hidden panes are never rendered.
3. **Wake-ups & ConPTY Resize:**
   - PTY output, command log, agent, notification and update changes call `NativeUiSink`, whose `WindowWaker` posts `WM_ATLAS_WAKE` at most once until the UI thread handles it, so noisy output never floods the message queue.
   - Resize calls (`ResizePseudoConsole`) are debounced (50 ms) and serialized per pane to prevent ConPTY full-screen redraw flicker.
4. **Screen Reading & Command Log in Rust (Zero UI Round-Trips):**
   - Raw ConPTY output passes directly through `CommandLogParser` in Rust before the VT shadow is updated.
   - Maintain a lightweight headless VT buffer in Rust (`vt100` crate, synced with PTY size, 5,000-line scrollback) per pane so `AgentDetector`, `agent.read`, `pane.read`, and `pane.wait_for_output` work **even when a pane is hidden**, with no UI round-trips.
   - `PaneHost::surface_snapshot` converts the VT shadow into a `TerminalSurfaceSnapshot` of resolved `RenderCell`s (`rows*cols`, cursor, mouse mode, `generation` bumped on output/scroll/resize); `PaneHost::scroll_viewport` moves the viewport through scrollback, clamped at both ends.

### 4.2 Windows Process Tree, Agent Detection & Stop Process
- **Process Tree (`process_tree.rs`):**
  - Snapshot processes via `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)` (500 ms TTL).
  - Read process command lines via `NtQueryInformationProcess(ProcessBasicInformation)` + PEB `RTL_USER_PROCESS_PARAMETERS` (cached by `(pid, creation_time)`).
  - **Windows-specific agent matching:**
    - Normalize `.exe`, `.cmd`, `.bat`, `.ps1` extensions and both `\` and `/` path separators.
    - Expand `interpreters` to include `node`, `bun`, `deno`, `python`, `python3`, `py`, `ruby`, `cmd`, `pwsh`, `powershell`, `sh`, `bash`, `wsl`.
    - Handle Windows package-manager shim chains (`powershell.exe` → `cmd.exe /d /s /c ... claude.cmd` → the interpreter running `...\claude\cli.js`).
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
- **`config.json` preferences** (`atlasterm-core::config`, snake_case keys on disk; unknown keys are kept on save):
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
- **Events.** In-app toasts are queued as `ToastPayload` and drawn by the shell's `ToastStack` after a `WM_ATLAS_WAKE`. Tray menu actions that need the UI (`newAgent`, `openSettings`) are dispatched in-process to the shell.
- **Windows integration.** Native toasts use WinRT on a dedicated MTA thread under AUMID `com.atlasterm.windows` (set with `SetCurrentProcessExplicitAppUserModelID`; dev runs without a registered AUMID fall back to a taskbar flash). Audio cues use `PlaySoundW` system aliases (`SystemExclamation` for blocked, `SystemAsterisk` for done); native toasts are silent so only one cue plays. Set `ATLASTERM_DISABLE_SOUND=1` to silence all cues.
- **Tray.** `atlasterm-win::tray` owns the always-present `Shell_NotifyIconW` icon (callback `WM_APP + 2`); right click shows the native tray menu. Left click jumps to the next blocked agent when the window is shown, otherwise restores it. With `keep_running_in_tray`, closing the main window hides it and panes keep running.

### 4.7 Native Rendering Engine (Win32 + Direct2D/DirectWrite) and `ui_kit`
Spec 08 adds a native rendering stack built only on Microsoft's `windows` crate (no third-party GUI or rendering crates). The native main shell (spec 09, `atlasterm-app::shell_window`) consumes it. It is split in two layers:
- **`atlasterm-core::ui_kit` (pure Rust, headless-tested).** `UiPalette` (Atlas Dark/Light, built on `theme::Rgb`), `Rect`/`Insets`/`Point` layout helpers, `HitRegistry` (per-frame regions with cursor and tooltip; hover, press, click, double-click, right-click and drag resolution, last-registered wins), `HoldTracker` (3 s press-and-hold, injected time, cancels past 4 px), `TextInputState` (caret, word jump, selection, undo, injected `Clipboard`) and `ScrollState` (wheel clamping, thumb geometry and drag). No Win32, no clocks.
- **`atlasterm-win` (Windows only, `#[cfg(windows)]`).**
  - `d2d_window` — Per-Monitor-V2 DPI awareness (set once, `E_ACCESSDENIED` ignored), a blocking `GetMessageW` loop with no idle timers (0% CPU when idle), and `WindowWaker`: a `Send + Sync` handle that posts `WM_ATLAS_WAKE` (`WM_APP + 1`) at most once until the UI thread handles it (`WakeFlag` `AtomicBool`). It translates paint, size, DPI (`WM_DPICHANGED` resizes to the suggested rect, calls `SetDpi` and recomputes cell metrics), cursor (`CursorShape` → `IDC_*`), mouse (capture, `TME_LEAVE`), wheel, key/char, focus, timer, `WM_DROPFILES` and close messages into `WindowEvent`s for a host-supplied `WindowHandler`. The titlebar follows `AppsUseLightTheme` (refreshed on `WM_SETTINGCHANGE`) through `DWMWA_USE_IMMERSIVE_DARK_MODE`, unless the host overrides it. Window data lives in an `Rc` owned by `GWLP_USERDATA` (released in `WM_NCDESTROY`) with each `wnd_proc` frame holding its own clone, and handler/painter/state sit in separate `RefCell`s borrowed with `try_borrow*` and never across `DestroyWindow`, `SetWindowPos`, `DefWindowProcW` or handler callbacks, so re-entrant messages cannot alias or free live state; wakers stop posting once the window is destroyed.
  - `d2d_painter` — `ID2D1Factory1` + `ID2D1HwndRenderTarget` (recreated on `D2DERR_RECREATE_TARGET`), a packed-colour brush cache cleared with the target, `FontSet` (Cascadia Mono → Consolas → Courier New terminal stack with cell metrics from font-face design metrics, Segoe UI Variable Text → Segoe UI chrome formats at 11/12/13/15 regular and semibold, 11/12 mono badge), pixel-snapped primitives (`fill_rect`, `fill_rounded_rect`, `stroke_rect`, `stroke_dashed_rect`, `push_clip`/`pop_clip`, ellipsis-trimmed `draw_text_clipped`) and vector `IconKind` icons. `FontSet` needs no window, so metrics are smoke-tested headlessly.
  - `terminal_painter` — paints a `TermFrame` (its own cell-row type; the host adapts VT snapshots to it). Pure `background_runs` / `foreground_runs` coalesce cells per row; non-ASCII glyphs (box drawing, powerline, CJK) are drawn as their own runs pinned to `col * cell_width`. Also paints selection, URL-hover underline, the block cursor (filled and inverted when focused, 1 px outline when not) and a 4 px scrollback thumb.

### 4.8 IME, Window Placement & Executable Resources (spec 11)
- **IME (`atlasterm-win::ime`).** On `WM_IME_STARTCOMPOSITION` and `WM_IME_COMPOSITION`, `d2d_window` asks the handler for `ime_caret()` (the focused pane's grid origin, cell size and cursor from the last paint) and moves the composition / candidate popup there with `ImmGetContext` → `ImmSetCompositionWindow(CFS_POINT)` → `ImmReleaseContext`. A `GCS_RESULTSTR` commit is read with `ImmGetCompositionStringW`, converted from UTF-16 to UTF-8 (surrogate pairs joined, lone surrogates become U+FFFD) and delivered as `WindowEvent::ImeCommit`, which the shell writes to the focused ConPTY pane in one write (modals and inline edits receive it char by char). The conversion and cursor → pixel mapping are pure functions with unit tests.
- **Window placement.** `AppConfig.window_placement` (`WindowPlacementConfig { x, y, width, height, maximized }`, optional, `#[serde(default)]`, Rust-owned) holds the main window's normal bounds in screen pixels. The shell saves it on `WM_EXITSIZEMOVE` and on close (including close-to-tray). On startup `window_placement::restore` checks the saved rect with `MonitorFromRect(.., MONITOR_DEFAULTTONULL)`; if no monitor matches it falls back to the primary work area (`SystemParametersInfoW(SPI_GETWORKAREA)`), otherwise it clamps into the work area it overlaps most (`EnumDisplayMonitors`). The clamp is pure (`WindowPlacementConfig::clamp_to` in `atlasterm-core`, monitors injected through `MonitorLayout`). The window is then shown normally or maximized.
- **Executable resources.** `crates/atlasterm-app/build.rs` compiles `AtlasTerm.rc` with `rc.exe` through `embed-resource`, embedding `icons/icon.ico` and `AtlasTerm.manifest` (`<dpiAwareness>PerMonitorV2</dpiAwareness>`, the Windows 10/11 `supportedOS` GUID, `Microsoft.Windows.Common-Controls` 6.0.0.0, `asInvoker`). `tests/exe_resources.rs` reads the built exe's PE resource directory and checks the manifest and icon resources.
- **Runtime dependencies.** Both exes use the hybrid CRT (VC++ runtime linked statically by each binary crate's `build.rs`, Universal CRT from Windows), so nothing needs to be installed on Windows 10 1809+ / Windows 11. `scripts/release.ps1` fails the release if either exe exceeds its size budget or imports a DLL outside the allowed system set (see `docs/RELEASING.md`).

### 4.9 Native Windows & Modal Inventory (spec 10)
All UI is native Win32 + Direct2D on the `d2d_window` host; each top-level window kind registers its own window class (`WindowConfig::class_name`).

| Window | Class | Module | Size / title | Opened by |
|---|---|---|---|---|
| Main shell | `AtlasTermD2DWindow` | `atlasterm-app::shell_window` | 1400x900, `AtlasTerm` | process start |
| Sessions | `AtlasTermSessionsWindow` | `atlasterm-app::sessions_window` | 960x540, `AtlasTerm — Sessions` | `Ctrl+Alt+H` (`OpenSessions` → `ShellCommand::SessionsWindow`), View ▸ Sessions Window, Recent ▸ Show all, a grid slot's *Past session…*, `sessions-window-params` |
| Settings | `AtlasTermSettingsWindow` | `atlasterm-app::settings_window` | 760x520, `AtlasTerm — Settings` | `Ctrl+,` (`OpenSettings` → `ShellCommand::Settings`), Edit ▸ Settings…, toolbar gear, tray, `settings-window-tab` |

Sessions and Settings are single instances (raised if already open), Per-Monitor DPI aware, idle at 0% CPU (blocking message loop, no timers), release their state on `WM_DESTROY`, and are closed when the main window closes. `keymap::aux_window_for` maps the two commands to the windows.

- **Sessions window.** Filter/sort/pick rules live in `atlasterm_core::sessions_view`. Toolbar: Sessions/Commands switch, search (title, summary, cwd, session id), Agent, Section and Scope (`Open · Today · 7 days · 30 days · All`, default 7 days) pickers, Resumable-only. Header click sorts, header right-click toggles the persisted `Panel` column; a bottom detail pane shows cwd, session id, resume and launch commands, summary and Panel. Enter / double-click focuses an open session or resumes an ended one; the right-click `HMENU` offers Resume in New Tab, Resume Split Right, Focus Pane, Copy Resume Command, Copy Session ID, Reveal Folder in Explorer, Rename…, Forget (confirm). Slot-pick mode shows `Choose a session for slot N` with Cancel, forces Resumable-only and dims non-resumable rows with a reason tooltip. The Commands tab is a virtualized newest-first table with a monospaced output preview; Insert at Prompt / Run Again / Run in New Tab / Save as Command… reach the main window's focused pane as a `sessions-command-action` event.
- **Settings window.** Tab state and the control → `config.json` mapping live in `atlasterm_core::settings_view`; `settings_window::rows` builds each tab's rows (General, Mouse, Notifications, Agents, Shortcuts). Every change is written through `ConfigStore` immediately and broadcast as `config-changed` through the `NativeUiSink` / `WindowWaker`, so the main window applies it live (font size rebuilds the DirectWrite cell metrics on its next frame). Shortcuts is generated from the keymap-checked `SHORTCUTS` table.
- **Modal layer.** `atlasterm-app::modal_layer` draws every dialog inside the main window: a dim scrim and one centered card on the existing `d2d_painter`, no extra HWND. It traps focus (Tab / Shift+Tab cycle the card's controls, outside clicks are swallowed), routes Enter / Esc / Space and text input, and returns a `ModalEffect` the shell runs through its services. The view models are the pure state machines in `atlasterm_core::modals`.

| Modal | View model | Trigger | Outcome |
|---|---|---|---|
| License Agreement | `LicenseGate` | first run while `!eula_ok()` (`launch_phase == Eula`) | *Agree* writes `eula_accepted_version = 1` via `ConfigStore`; *Quit* posts `PostQuitMessage(0)` with zero spawns; Esc does nothing |
| Choose the folder AtlasTerm starts in | `DefaultFolderModal` | after the EULA when `needs_first_launch_prompt` | *Choose…* (`shell_ui::pick_folder`) or *Use Home* persists `default_folder` |
| Resume agent sessions later | `IntegrationOfferModal` | after the folder prompt when `pending_offer` is non-empty | *Install* runs the installer for checked kinds; *Not now* calls `mark_offered`; both persist `offered_integrations` |
| About AtlasTerm | `AboutModal` | Help ▸ About, Settings ▸ General ▸ About | version, EULA text, `windows-rs` / `vt100` / `rusqlite` acknowledgements |
| New Section… | `NewSectionModal` | `Ctrl+Shift+N`, `Ctrl+Shift+O`, Explorer folder drop | name + default/chosen folder; empty names disable Create |
| Remove Section… | `RemoveSectionModal` | section ▸ Remove Section… | move sessions or close them; saved commands *Move to All* / *Delete with section*; the last section cannot be removed |
| New Agent… | `NewAgentModal` | `Ctrl+Alt+N`, tray, a grid slot's *New session…* (slot preselected) | 17 manifests + Plain Shell, label, placement, cwd, prompt, live launch preview |
| New Worktree… / Remove Worktree… | `NewWorktreeModal` / `RemoveWorktreeModal` | `Ctrl+Alt+G`; worktree section ▸ Remove Worktree…, Inspector | branch `agent/<kind>-<yyyymmdd-hhmm>`, `.atlasterm.yaml` plan preview; dirty worktrees need *Force* |
| Paste N lines? / OSC 52 / Update available | `PromptQueue` | multiline paste, `osc52-write`, `update-available` | FIFO; the prompted pane's input is held until it resolves |

---

## 5. Phased Build Plan

### Phase 1 — Workspace Scaffold + Vertical Slice (ConPTY Single Pane)
- Workspace crates (`atlasterm-core`, `atlasterm-win`, `atlas-cli`, `atlasterm-app`).
- `conpty.rs`: spawn `pwsh.exe` / `powershell.exe`, resize, I/O channels with backpressure, clean exit.
- Native Direct2D terminal painter over the `vt100` shadow with Atlas Dark/Light theme.
- **Done when:** Interactive PowerShell pane runs cleanly with resize, colors, copy/paste, and `cargo test` passes.

### Phase 2 — Core Domain Model, Persistence & Shell UI
- `Session`, Sections/Workspaces, `Tab`, `Pane`, `SplitNode`, 2/3/4 layout grids, `SidebarTree`, Windows-safe `GitProbe`, `SessionStore` (`session.json` + snapshots/backups), `DefaultFolder`.
- Native shell UI: Toolbar, collapsible Sections Sidebar (worktree grouping, press-and-hold (3 s), Enter, or context-menu rename; name-on-create, drag-and-drop), Tab bar, draggable SplitTree, 2/3/4 empty-slot Grids, Windows keymap, Mouse preferences, multiline paste modal.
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
- Inno Setup installer and portable zip bundling only `AtlasTerm.exe` + `atlas.exe` (`scripts/release.ps1`, with the binary size and DLL-import check).
- IMM32 IME popup at the pane cursor, multi-monitor window placement persistence, embedded icon + PerMonitorV2 manifest (spec 11).
- **Done when:** Clean Windows install/uninstall works, `atlas` is on `PATH` in a fresh shell, and the full Rust test suite is green.
