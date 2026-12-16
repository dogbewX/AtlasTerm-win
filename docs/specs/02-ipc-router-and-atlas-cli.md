# 02 — Local Named Pipe IPC Server, `APIRouter`, and `atlas.exe` CLI (Phase 5A)

**Goal:** Bring full macOS Spec 12 + Specs 16/26/27/29/30 CLI & RPC parity to `AtlasTerm-win`: a local Windows Named Pipe NDJSON server inside `atlasterm-app`, stable short public IDs (`w1`, `w1:t2`, `w1:p3`), a pure-Rust `APIRouter` + `APIEventHub` in `atlasterm-core`, and the standalone `atlas.exe` CLI (`crates/atlas-cli`) with offline `sessions.db` fallback.

**Reference:** `C:\workspaces\AtlasTerm\docs\specs\12-socket-api-cli.md`, `C:\workspaces\AtlasTerm\docs\agent-skill\ATLASTERM.md`, and `C:\workspaces\AtlasTerm\Sources\AtlasTermKit\API\`.

**Depends on:** nothing.

---

## 1. Public IDs (`w<N>`, `w<N>:t<M>`, `w<N>:p<K>`)

1. Persist monotonic short public IDs on sections/workspaces (`w1`, `w2`, …), tabs (`w1:t1`, …), and panes (`w1:p1`, …) in `Session` (`session.json`), assigning any missing public IDs on load so older `session.json` files upgrade seamlessly.
2. When a tab moves to another section (`tab.move` / `section.remove --move-to` / auto-group reconcile), reassign its tab and pane prefixes under the destination section (`w1:t3` → `w2:t1`) and emit `tab.moved { tab, from, to, old_ids, new_ids }`.
3. Export `ATLASTERM_PANE=<public_id>` and `ATLASTERM_SOCKET=<pipe_path>` into every ConPTY pane environment at spawn time (`pane_host.rs`).

---

## 2. Wire Protocol, EventHub & `APIRouter` (`crates/atlasterm-core/src/api/`)

1. **NDJSON Framing & Wire Types (`wire.rs`):**
   - `LineFramer` for newline-delimited UTF-8 JSON messages.
   - Request: `{ "id": <string|int>, "method": "<area>.<verb>", "params": { ... } }`.
   - Success response: `{ "id": ..., "ok": true, "result": ... }`.
   - Error response: `{ "id": ..., "ok": false, "error": { "code": "not_found"|"invalid_params"|"unsupported"|"conflict"|"agent_blocked"|"timeout", "message": "..." } }`.
   - Event line (no `id`): `{ "event": "<name>", "data": { ... } }`.
2. **`APIEventHub` (`events.rs`):**
   - Supports `events.subscribe { filters?: [...] }` matching exact names or `prefix.*` wildcards (`workspace.*`, `section.*`, `tab.*`, `pane.*`, `layout.updated`, `history.updated`).
   - Per-subscriber ring queue capped at 1,000 pending events; overflow emits `{ "event": "events_lost", "data": {} }` and closes that subscription.
3. **`ReportPrecedence` & `KeyEncoder`:**
   - `pane.report_agent` overrides screen-regex detection for 5 s after a report and indefinitely while reports arrive at least every 30 s (`ReportPrecedence.swift` parity).
   - `KeyEncoder` maps key chords (`enter`, `esc`, `tab`, `shift+tab`, `backspace`, `delete`, `up`, `down`, `left`, `right`, `home`, `end`, `pageup`, `pagedown`, `ctrl+a`..`ctrl+z`, `ctrl+c`, `alt+<key>`) to terminal VT byte sequences.
4. **Trait-Injected `APIRouter` (`router.rs`):**
   - Dispatches all macOS `v2.0.6` methods against trait seams so every handler is 100% unit-testable without Tauri or Win32 pipes:
     - `server.ping`, `server.version`, `server.schema`
     - `session.snapshot`
     - `section.create | list | get | rename | set_default_folder | remove | focus` and `workspace.create | list | get | focus | rename | close | reconcile`
     - `tab.create | list | get | focus | rename | close | move | grid | zoom_out | layout | fill_slot | clear_slot`
     - `pane.split | list | get | focus | rename | close | zoom | neighbor | send_text | send_keys | run | read (visible|recent|detection) | wait_for_output | process_info | processes | signal | report_agent | report_agent_session | report_metadata`
     - `agent.list | get | read | explain | prompt (fails with agent_blocked if already blocked; optional synchronous wait) | wait (pinned to initial occupant PID; fails with not_found if process exits/replaced) | send_keys | focus | start | rename`
     - `history.list | get | rename | forget | prune | resume`
     - `session.commands`, `commands.search`, `commands.saved.list | save | delete | run`
     - `notification.show`
     - `events.subscribe`

---

## 3. Windows Named Pipe Transport (`crates/atlasterm-win/src/pipe_server.rs` & `pipe_client.rs`)

1. **Async Named Pipe Server (`pipe_server.rs`):**
   - Listens on `atlasterm_win::default_pipe_path()` (`\\.\pipe\atlasterm-<username>`, overridable via `ATLASTERM_SOCKET`) using Tokio `ServerOptions` (`first_pipe_instance` on initial bind, multi-instance loop accepting concurrent CLI clients, current-user DACL security attributes so other local users cannot connect).
   - Started automatically when `atlasterm-app` boots and shut down cleanly on app exit. State mutations performed via RPC emit `"session-updated"` / `"registry-changed"` Tauri events so the React UI updates live!
2. **Blocking Named Pipe Client (`pipe_client.rs`):**
   - Lightweight synchronous Win32 `CreateFileW` / `ReadFile` / `WriteFile` client (handling `ERROR_PIPE_BUSY` with `WaitNamedPipeW` retry up to 500 ms) so `atlas-cli` stays tiny and needs no Tokio runtime.

---

## 4. `atlas.exe` CLI (`crates/atlas-cli` & `crates/atlasterm-core/src/api/cli.rs`)

1. Implement `CLIParser` and `CLIOutputFormatter` supporting `--json` and human-readable table/text output for:
   - `atlas snapshot` / `atlas server ping|version|schema`
   - `atlas section ...` & `atlas workspace ...`
   - `atlas tab ...`
   - `atlas pane ...`, `atlas ps [<pane>]`, `atlas stop [<pane>] [--signal interrupt|terminate|kill]`
   - `atlas agent list|get|read|explain|prompt|wait|send-keys|focus|start|rename`
   - `atlas sessions list|show|rename|forget|prune|resume`
   - `atlas commands [--session|--pane] [--last N] [--grep <text>] [--output] [--json]` and `atlas commands saved|save|delete|run`
   - `atlas notify "<title>" [--body "..."] [--sound none|done|request] [--pane <id>]`
   - `atlas events subscribe [--filter <pattern>...]`
2. **Standard Exit Codes:** `0` = OK, `1` = API error (`error: <code>: <message>` on stderr), `2` = usage error, `3` = connection error (`AtlasTerm is not running` on stderr).
3. **Offline Direct SQLite Fallback:** When the Named Pipe is not running, `atlas sessions list|show|rename|forget|prune` and `atlas commands` open `%LOCALAPPDATA%\AtlasTerm\sessions.db` directly and succeed with exit code `0` (`atlas sessions resume` requires the app running and exits `3`).
4. **Agent Skill Guide:** Add `docs/agent-skill/ATLASTERM.md` tailored for agents running in Windows PowerShell / CMD / Git Bash panes (`$env:ATLASTERM_PANE` / `$ATLASTERM_PANE`) and link it from `AGENTS.md`.

---

## Acceptance & Verification

- Comprehensive unit tests for `LineFramer`, `WireCodec`, `KeyEncoder`, `ReportPrecedence`, `APIEventHub` (including 1,000-event overflow), `APIRouter` (happy path + every `APIErrorCode`, `agent.wait` PID-pinning, `agent.prompt` `agent_blocked`), `CLIParser` table tests, Named Pipe client/server integration test on a random test pipe name, and offline `atlas-cli` SQLite commands.
- `pwsh -NoProfile -File scripts/check.ps1` passes cleanly.
