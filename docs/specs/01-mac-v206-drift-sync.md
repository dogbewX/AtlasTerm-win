# 01 — macOS `v2.0.3`–`v2.0.6` Parity Drift Sync (Phases 2–4 Hardening)

**Goal:** Align the existing Phases 2–4 implementation in `AtlasTerm-win` with the refinements shipped in macOS `AtlasTerm` `v2.0.3`, `v2.0.4`, `v2.0.5`, and `v2.0.6` (read-only reference at `C:\workspaces\AtlasTerm`).

**Depends on:** nothing.

---

## 1. SQLite Migration v5 & Global Ranked Command History (macOS `v2.0.4`)

Reference: `C:\workspaces\AtlasTerm\Sources\AtlasTermKit\Registry\Migrations.swift` and `CommandLogStore.swift` (`RankedCommand` & `rankedUniqueCommands`).

1. **Migration v5 (`crates/atlasterm-core/src/registry/migrations.rs`):**
   - Bump `LATEST_VERSION` from `4` to `5`.
   - Add `MIGRATION_V5`:
     ```sql
     CREATE INDEX shell_commands_trimmed_command_started ON shell_commands (TRIM(command), started_at DESC);
     ```
   - Add migration tests confirming both fresh DBs and existing v4 DBs migrate cleanly to `PRAGMA user_version = 5`.
2. **`RankedCommand` & `ranked_unique_commands` (`crates/atlasterm-core/src/registry/command_log_store.rs` & `types.rs`):**
   - Add `RankedCommand { pub command: String, pub count: usize, pub last_run: ShellCommandRecord }` (`#[serde(rename_all = "camelCase")]`).
   - Implement `ranked_unique_commands(&self, limit: usize, matching: Option<&str>) -> Vec<RankedCommand>`:
     - Groups non-empty commands (`TRIM(command) != ''`) across **every logged session** by `TRIM(command)`.
     - Ranks groups by `MIN(COUNT(*), 10) DESC`, then by the newest run (`MAX(started_at) DESC, MAX(id) DESC`) — everything run 10+ times sits together at the top in recency order, then 9s, 8s, …, with no time window.
     - When `matching` is non-empty, keeps groups where `TRIM(command)` or `output` of *any* run in that group matches (`LIKE` with escaped `%`, `_`, `\`); `count` and `last_run` still reflect the whole group.
3. **Tauri Backend (`crates/atlasterm-app/src/registry_commands.rs`):**
   - Expose `registry_ranked_commands(limit: Option<usize>, matching: Option<String>) -> Vec<RankedCommand>` (default `limit = 10`).
4. **Inspector ▸ Commands ▸ History (`ui/src/shell/CommandsTab.tsx` & `SessionClient.ts`):**
   - Replace the per-pane chronological list in `HISTORY` with the global ranked unique commands (`limit = 10`, filtered via `matching: historyQuery`). History is reusable from a brand-new pane even when the focused session has run 0 commands.
   - Each row displays: ☆/★ bookmark toggle (★ whenever any visible saved entry has the same trimmed text; clicking ☆ saves to `all` (`∞`) without opening the editor; clicking ★ removes the narrowest-scope matching saved entry — `session`, then `section`, then `all` — with Undo) · exit-status dot of `lastRun` (`done` for `0`, `blocked` for non-zero, `working` while running) · command on one tail-truncated monospaced line · `×N` count chip with the real run count when `count > 1` (hidden when `count == 1`) · `lastRun` duration.
   - Clicking a row expands `lastRun`'s captured output (`…N KB skipped…` when truncated); double-click inserts the command at the prompt without Enter; `Ctrl`+double-click runs it.
   - *Show all* opens the `Sessions` window on the `Commands` tab filtered to the focused session (when the focused pane has a logged session) or with the current search text.

---

## 2. Inspector ▸ Commands Section Order & Saved Delete/Undo UX (macOS `v2.0.3`)

Reference: `C:\workspaces\AtlasTerm\docs\design\SHELL.md` ("### Commands (spec 29)") and `CHANGELOG.md` (`2.0.3`).

1. **Section Ordering in `ui/src/shell/CommandsTab.tsx`:**
   - Render sections strictly in order: **`SAVED`** (top) → **`RECENT IN THIS SESSION`** (middle, scrolling ~6 visible rows, logged shells) → **`HISTORY`** (bottom).
2. **Saved Row Trailing Bookmark Remove & Keyboard Delete:**
   - Every `SAVED` row ends with an always-visible filled accent bookmark button (*Remove from Saved*): clicking it deletes that saved command (never inserting or running it) and shows the 10-second inline `"Deleted <name>"` Undo bar (`Ctrl+Z` restores it).
   - Make `SAVED` rows keyboard-focusable (`tabIndex={0}`): pressing `Backspace` or `Delete` on a focused row removes it with the same 10-second Undo bar.
   - Saving or unsaving in `SAVED`, `RECENT IN THIS SESSION`, or `HISTORY` immediately updates all three lists.

---

## 3. Sidebar 3-Second Press-and-Hold Inline Rename (macOS `v2.0.3`)

Reference: `C:\workspaces\AtlasTerm\docs\design\SHELL.md` lines 55–60 and `CHANGELOG.md` (`2.0.3`).

1. **Remove Double-Click Rename (`ui/src/shell/Sidebar.tsx`):**
   - Plain click and double-click on a section, layout, or session row in the sidebar must **never** start an inline rename.
2. **3-Second Press-and-Hold Gesture + Progress Fill:**
   - Holding pointer-down on a section, layout, or session row without moving > 4 px for **3,000 ms** triggers inline rename on that row.
   - While held (after a brief ~150 ms threshold so ordinary clicks show no flash), animate a subtle left-to-right selection-tint progress fill across the row (`0% → 100%` over 3 s). Releasing early, dragging, or moving > 4 px cancels the hold cleanly so normal click and tab drag-and-drop continue working unimpeded.
3. **Keyboard & Context Menu Rename Triggers:**
   - Pressing `Enter` while the sidebar holds focus starts inline rename on the last clicked sidebar row (else the focused section).
   - Right-click context menu on section, layout, and session rows offers `Rename…` (committing on `Enter`/blur, cancelling on `Escape`; empty section name keeps the previous name; empty layout/session name restores automatic title).

---

## 4. Child Process `ATLASTERM_AGENT` Env Reader & Negative Screen Fixtures

1. **PEB Environment Extraction (`crates/atlasterm-win/src/process_tree.rs` & `crates/atlasterm-core/src/agents/`):**
   - Extend `ProcessInfoRecord` with `pub env_agent_hint: Option<String>` (default `None`).
   - On Windows, read `RTL_USER_PROCESS_PARAMETERS.Environment` (`EnvironmentSize` capped at 64 KB, cached alongside `cmdlines` by `(pid, creation_time_100ns)`) to extract `ATLASTERM_AGENT` if present in the UTF-16 `KEY=VALUE\0...\0\0` block.
   - In `AgentDetector`, when a descendant process has `env_agent_hint` matching a known manifest ID, match that manifest with `AgentMatchRule::Env` ahead of process-name matching (matching macOS `AgentDetector.swift`).
   - Add a Windows unit test spawning a child process with `ATLASTERM_AGENT=claude` and verifying `WindowsProcessTree` extracts `Some("claude")`.
2. **Negative Screen Fixtures (`crates/atlasterm-core/tests/`):**
   - Copy `C:\workspaces\AtlasTerm\Tests\AtlasTermKitTests\Fixtures\screens\negative\antigravity-streaming.txt` to `crates/atlasterm-core/tests/fixtures/screens/negative/antigravity-streaming.txt`.
   - Extend `manifest_fixtures.rs` to assert negative fixtures never falsely match `blocked` or `done`.

---

## Acceptance & Verification

- Unit tests cover Migration v5, `ranked_unique_commands` (capping at 10, tie-breaking by recency, output search, total count preservation), `ATLASTERM_AGENT` env matching, negative screen fixtures, and UI helper logic.
- `pwsh -NoProfile -File scripts/check.ps1` passes with zero warnings or errors.
