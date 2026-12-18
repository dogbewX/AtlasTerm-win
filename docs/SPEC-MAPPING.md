# macOS Spec Parity Mapping (01–30)

Maps the original macOS [AtlasTerm](https://github.com/dogbewX/AtlasTerm) specifications (`docs/specs/01..30`) to **AtlasTerm-Win** milestones and highlights the key Windows deltas.

| Spec | Feature | Windows Phase | Key Windows Delta |
|---|---|---|---|
| 01 | Terminal pane | Phase 1 | ConPTY (`atlasterm-win`) + `vt100` shadow painted by the native Direct2D `terminal_painter`, replacing SwiftTerm |
| 02 | Session model + persistence | Phase 2 | `%LOCALAPPDATA%\AtlasTerm\session.json`, Windows path/drive normalization |
| 03 | Shell UI (sidebar, tabs, splits, shortcuts) | Phase 2 | Native Win32 + Direct2D shell (`shell_window`), Windows `Ctrl+Shift`/`Alt` keymap |
| 04 | Agent detection + state machine | Phase 3 | Toolhelp32 + PEB cmdline, `.exe`/`.cmd`/package-manager shim unwrapping, headless `vt100` shadow |
| 05 | Agents in UI (dots, launcher, focus-next-blocked) | Phase 3 / spec 10 | `Ctrl+Alt+B`, Inspector `Info`, New Agent… card in the main window's Direct2D `modal_layer` (`Ctrl+Alt+N`) |
| 06 | Notifications & Do-Not-Disturb | Phase 6 | Windows Toast notifications + in-app toast + Windows audio cues |
| 07 | Git worktrees per agent | Phase 2 / Implemented (spec 06) | Windows-safe `.git` / `gitdir:` detection & grouping in Phase 2; list/create/open/remove, Inspector git status and `atlas worktree` implemented by spec 06 |
| 08 | Settings window | Implemented (spec 10) | Native Win32 + Direct2D `settings_window` (`Ctrl+,`, 760x520) over `settings_view` + `config.json` (replaces `UserDefaults`); changes apply live via `WindowWaker` |
| 09 | Menu bar extra | Phase 6 | Windows System Tray icon + context menu + blocked badge |
| 10 | App bundle, icon, `atlas` CLI install | Phase 5–6 / spec 11 | Icon + PerMonitorV2 manifest embedded with `rc.exe`; portable zip + Inno Setup installer holding only `AtlasTerm.exe` + `atlas.exe` (size and system-DLL import check); `HKCU\Environment` user `PATH` registration for `atlas.exe` |
| 11 | aiFactory bridge | Phase 5 | Identical NDJSON RPC surface over Named Pipe |
| 12 | Local socket API + `atlas` CLI | Phase 5 | Windows Named Pipe (`\\.\pipe\atlasterm-<user>`) + standalone Rust `atlas.exe` |
| 13 | Detection & restore hardening | Phase 2–3 | Child-tree foreground heuristic (no `tcgetpgrp`), snapshots/backups, OSC 7 CWD |
| 14 | Native agent resume via integrations | Phase 3–5 | PowerShell/CMD/Bash argument quoting + Windows hook commands |
| 15 | Appearance (System / Light / Dark) | Phase 1 & 6 | Windows system theme detection + Atlas Dark / Atlas Light chrome & terminal themes |
| 16 | Session registry (`sessions.db`) | Phase 4 | Identical SQLite WAL schema & v1–v5 migrations via `rusqlite` |
| 17 | Sessions screen & Recent sidebar | Implemented (spec 10) | Native Win32 + Direct2D `sessions_window` (`Ctrl+Alt+H`, 960x540) over `sessions_view`: sortable table, Commands tab, slot pick mode |
| 18 | Hook-reported agent state | Phase 5 | `atlas.exe` hook stdin mode (no `/bin/sh` wrapper required) |
| 19 | Worktree bootstrap (`.atlasterm.yaml`) | Implemented (spec 06) | Copy/symlink-junction-hardlink links/setup/env on Windows, implemented by spec 06; see [worktree-bootstrap.md](worktree-bootstrap.md) |
| 20 | Manifest quality harness | Phase 3 | Ported fixture runner in `cargo test -p atlasterm-core` |
| 21–22 | Session grid & layout-first empty slots | Phase 2 & 4 | Native 2 / 2-stacked / 3 / 4 layout grids + mouse drag-and-drop |
| 23 | Bundled agent integrations | Phase 5 | Direct `atlas.exe` hook invocation + `%USERPROFILE%` config targets |
| 24 & 26 | Sections & auto-group by folder | Phase 2 | Identical section model, Windows case-insensitive path prefix matching |
| 25 | Mouse support | Phase 2 / spec 10 | Native Shift-select, copy-on-select, middle-click paste; Multiline Paste and OSC 52 prompts queue FIFO in `modal_layer` |
| 27 | Command log (OSC 133 / 9133) | Phase 4 | `atlasterm.ps1` (PowerShell 5.1 + 7) + Git Bash/WSL shims feeding identical `CommandLogParser` |
| 28 | Update notice (`versions.json`) | Phase 6 | Add Windows `msi`/`exe` field alongside `dmg`/`zip` |
| 29 | Saved commands + Recent in session | Phase 4 | Identical `saved_commands` table & Inspector `Commands` tab |
| 30 | Stop process (Interrupt / Terminate / Force Kill) | Phase 3 | `\x03` to ConPTY for Interrupt; descendant walk + Job Object `TerminateProcess` for Terminate/Kill |
