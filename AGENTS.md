# AGENTS.md — AtlasTerm-Win

A native Windows desktop terminal for running many AI coding agents at once, built as a **Rust + Tauri v2 + React/TypeScript + `xterm.js`** workspace. Read `README.md`, `docs/ARCHITECTURE.md`, and `docs/SPEC-MAPPING.md` first.

## Setup and Checks
- Rust checks (when `cargo` is installed): `cargo test --workspace` and `cargo clippy --workspace --all-targets` must pass.
- Frontend checks: `npm --prefix ui run typecheck`, `npm --prefix ui run test`, and `npm --prefix ui run build` must succeed.
- Never leave a running GUI process behind from a build, check, or review step — verification is automated tests and builds, not launching the desktop window interactively.
- Do not modify the sibling macOS repository (`C:\Workspace\AtlasTerm`); treat it as a read-only reference for specs and fixtures.

## Where Things Go
- `crates/atlasterm-core/` — **pure Rust, OS/UI-agnostic** domain library: session & layout models, persistence schemas, 17 agent JSON manifests, state detection, resume quoting, `CommandLogParser` (OSC 133/9133/7), SQLite `sessions.db` registry/command log/saved commands, JSON-RPC `APIRouter`, `CLIParser`, themes, and update manifest policy. Everything touching Win32, processes, filesystems, or clocks must be trait-injected so unit tests run headlessly.
- `crates/atlasterm-win/` — Windows OS implementations of `atlasterm-core` traits: ConPTY, Toolhelp32 + PEB process-tree snapshots, foreground/descendant stop (`Interrupt`/`Terminate`/`Force Kill`), Named Pipe IPC server/client, `%LOCALAPPDATA%\AtlasTerm` paths, and `HKCU\Environment` `PATH` registration.
- `crates/atlas-cli/` — thin `atlas.exe` CLI binary (`atlasterm-core` + `atlasterm-win` client only; no Tauri/WebView dependencies). Must remain fast-starting (~5 ms) because agent hooks invoke it on every session start.
- `crates/atlasterm-app/` — Tauri v2 host: wires `atlasterm-core` + `atlasterm-win` to Tauri commands, binary PTY channels (credit/ACK backpressure), system tray, Windows Toast notifications, and multi-window lifecycle (`Main`, `Sessions`, `Settings`).
- `ui/` — React 19 + TypeScript + Vite frontend.

## Critical Architectural Rules
1. **Terminal controllers live outside React state.** `ui/src/terminal/TerminalManager.ts` owns all `xterm.js` `Terminal` instances and addons. React components only mount/unmount host `<div>` elements—moving panes across tabs, splits, or grid slots must never destroy or restart a ConPTY process.
2. **WebGL context pooling.** Cap active `@xterm/addon-webgl` instances with an LRU pool (max 6) and fall back to the default Canvas renderer for inactive/background panes.
3. **ConPTY backpressure and resize discipline.** Batch PTY output chunks in Rust with a per-pane in-flight byte cap (512 KB) + frontend ACK, and debounce/serialize `ResizePseudoConsole` calls to avoid flicker.
4. **Rust owns screen reading and command logging.** Tap raw ConPTY bytes in Rust for `CommandLogParser` and maintain a headless VT shadow (`vt100`) per pane so agent detection and `pane.read` work even for hidden panes with zero WebView round-trips.
5. **Thin UI, thick core.** UI components read synced state and dispatch intents to Rust; never duplicate detection, persistence, or SQLite logic in TypeScript.
6. **Windows path & shell safety.** Always normalize `\` vs `/`, drive letters (`C:\...`), `.exe`/`.cmd`/`.bat` extensions, `;`-delimited `PATH`, and shell-specific quoting (PowerShell 5.1/7, Git Bash, CMD, WSL).
7. **UI copy & shortcuts.** Terse developer-tool copy, no emoji in UI chrome. Every shortcut follows the Windows keymap in `docs/ARCHITECTURE.md` so terminal `Ctrl` chords (`Ctrl+C`, `Ctrl+W`, `Ctrl+R`, etc.) are never hijacked.
8. **Commit messages:** Imperative, one line, stating what and why.
