# AGENTS.md — AtlasTerm-Win

A native Windows desktop terminal for running many AI coding agents at once, built as a pure **Rust + Win32 + Direct2D/DirectWrite** Cargo workspace (Microsoft `windows` crate only; no WebView). Read `README.md`, `docs/ARCHITECTURE.md`, and `docs/SPEC-MAPPING.md` first.

## Setup and Checks
- Unified check script: `pwsh -NoProfile -File scripts/check.ps1` (Cargo only; `-Quick` runs `cargo check --workspace --all-targets`).
- Rust checks: `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` must pass.
- Never leave a running GUI process behind from a build, check, or review step — verification is automated tests and builds, not launching the desktop window interactively.
- Do not modify the sibling macOS repository (`C:\workspaces\AtlasTerm`); treat it as a read-only reference for specs and fixtures.

## Where Things Go
- `crates/atlasterm-core/` — **pure Rust, OS/UI-agnostic** domain library: session & layout models, persistence schemas, 17 agent JSON manifests, state detection, resume quoting, `CommandLogParser` (OSC 133/9133/7), SQLite `sessions.db` registry/command log/saved commands, JSON-RPC `APIRouter`, `CLIParser`, themes, and update manifest policy. Everything touching Win32, processes, filesystems, or clocks must be trait-injected so unit tests run headlessly.
- `crates/atlasterm-win/` — Windows OS implementations of `atlasterm-core` traits: ConPTY, Toolhelp32 + PEB process-tree snapshots, foreground/descendant stop (`Interrupt`/`Terminate`/`Force Kill`), Named Pipe IPC server/client, `%LOCALAPPDATA%\AtlasTerm` paths, `HKCU\Environment` `PATH` registration, the Direct2D window host and painters, IMM32 IME positioning (`ime`), and main-window placement (`window_placement`).
- `crates/atlas-cli/` — thin `atlas.exe` CLI binary (`atlasterm-core` + `atlasterm-win` client only; no GUI/WebView dependencies). Must remain fast-starting (~5 ms) because agent hooks invoke it on every session start. See [docs/agent-skill/ATLASTERM.md](docs/agent-skill/ATLASTERM.md) for agent CLI usage.
- `crates/atlasterm-app/` — `AtlasTerm.exe`, the native Win32 + Direct2D shell: `main.rs` message loop, `shell_window.rs` (3-column main window), pure-Rust `shell_layout.rs` / `shell_model.rs` / `keymap.rs`, in-process service calls into `atlasterm-core` + `atlasterm-win`, `NativeUiSink` wake-ups, tray, menus, and Windows Toast notifications. `build.rs` embeds `icons/icon.ico` and `AtlasTerm.manifest` (PerMonitorV2, Common Controls v6) with `rc.exe`. No WebView, localhost server or external assets.

## Critical Architectural Rules
1. **Panes live in `PaneHost`, not in the view.** `PaneHost` owns every ConPTY process, VT shadow and scrollback; the shell only lays out pane rectangles—moving panes across tabs, splits, or grid slots must never destroy or restart a ConPTY process.
2. **Native rendering only.** Paint panes with `atlasterm-win::terminal_painter` (Direct2D/DirectWrite) from `PaneHost::surface_snapshot`, only for visible panes; never add a WebView or third-party GUI/rendering crate.
3. **Wake-up and resize discipline.** Background output and service changes wake the UI thread through `NativeUiSink` / `WindowWaker` (`WM_ATLAS_WAKE`, coalesced), and `ResizePseudoConsole` calls are debounced/serialized to avoid flicker.
4. **Rust owns screen reading and command logging.** Tap raw ConPTY bytes in Rust for `CommandLogParser` and maintain a headless VT shadow (`vt100`) per pane so agent detection and `pane.read` work even for hidden panes with no UI round-trips.
5. **Thin shell, thick core.** Shell code reads state from services and dispatches intents to them; keep hit-testing and view-model logic pure (`shell_layout`, `shell_model`, `keymap`) and never duplicate detection, persistence, or SQLite logic in the shell.
6. **Windows path & shell safety.** Always normalize `\` vs `/`, drive letters (`C:\...`), `.exe`/`.cmd`/`.bat` extensions, `;`-delimited `PATH`, and shell-specific quoting (PowerShell 5.1/7, Git Bash, CMD, WSL).
7. **UI copy & shortcuts.** Terse developer-tool copy, no emoji in UI chrome. Every shortcut follows the Windows keymap in `docs/ARCHITECTURE.md` so terminal `Ctrl` chords (`Ctrl+C`, `Ctrl+W`, `Ctrl+R`, etc.) are never hijacked.
8. **Commit messages:** Imperative, one line, stating what and why.

<!-- aifactory:start -->
## Submitting work to aiFactory

This project is registered with aiFactory as `atlasterm-win`.

- Check the Line first: `factory status` (don't queue duplicates)
- Submit work: `node ~/aiFactory/dist/cli.js add atlasterm-win "<request>"`
- Or backlog: append `- [ ] <request>` to `~/aiFactory/data/backlog/atlasterm-win.md`
- Dashboard: http://localhost:4400
- Rules: never edit factory files directly; don't leave uncommitted changes while jobs merge (or resolve with resolve-dirty if blocked)
- Guide: see `~/aiFactory/skills/aifactory/SKILL.md`

### Run a command

- Run something in this project's folder: inbox kind `run_command` with `"project": "atlasterm-win"` and exactly one of `command`, `script` or `ask` (plain English)
- The result file `data/inbox/done/<id>.result.json` carries the run id; read it with `factory run show <run-id>` and `factory run log <run-id>`
- Risky commands (sudo, deletes outside the folder, forced git, system changes, secrets) wait for the owner to approve; agents cannot approve runs

### Fix me

- When the owner asks for it, add the word fixme in square brackets anywhere in the request (`node ~/aiFactory/dist/cli.js add atlasterm-win "<request> [fixme]"`), or send `factory fixme <job-id> [on|off]` (inbox kind `fixme`)
- The Doctor then resolves and approves every stop on that job (at most 12 actions); deletions with no undo path, secrets and accounts, and money still stop for the owner; agent runs cannot send `fixme`
<!-- aifactory:end -->
