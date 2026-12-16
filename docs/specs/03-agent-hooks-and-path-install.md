# 03 — Bundled Agent Hook Integrations & `atlas` PATH Installer (Phase 5B)

**Goal:** Zero-dependency Windows session hooks for Claude Code, Codex CLI, Antigravity CLI (`agy`), and GitHub Copilot CLI so every agent conversation started in an `AtlasTerm` pane automatically reports its session ID for 1-click resume, plus user `PATH` installation for `atlas.exe` and the first-launch Integration Offer modal (macOS Specs 10, 14, 18, 23 parity).

**Reference:** `C:\workspaces\AtlasTerm\docs\specs\23-agent-integrations-bundled.md` and `C:\workspaces\AtlasTerm\Sources\AtlasTermKit\Integrations\`.

**Depends on:** `02-ipc-router-and-atlas-cli.md`.

---

## 1. Hook Stdin Mode in `atlas.exe`

1. Support `atlas pane report-agent-session --agent <kind> [--session <id> | --stdin-json] [--field <name>...] [--session-env <VAR>]`:
   - In `--stdin-json` mode (used by installed agent hooks):
     - If `ATLASTERM_PANE` is unset or empty, **immediately exit `0` with zero stdout/stderr output** (never block or fail an agent outside AtlasTerm!).
     - Check `--session-env` (or default `ANTIGRAVITY_CONVERSATION_ID` when `--agent antigravity`) first; otherwise read stdin (non-blocking / capped at 64 KB) and extract the first non-empty string field matching `--field` or per-agent defaults (`session_id` for `claude`/`codex`, `conversationId` for `antigravity`, `sessionId` for `copilot`).
     - Validate session ID against `^[A-Za-z0-9._:-]{1,128}$`.
     - Send `pane.report_agent_session` over the Named Pipe (computing `resume_command` from the bundled manifest's `resumeCommand` template). Any connection or parse failure in `--stdin-json` hook mode silently exits `0` so the host agent CLI is never disrupted.
2. Ensure `crates/atlasterm-core/assets/manifests/antigravity.json` includes `"resumeCommand": ["agy", "--conversation", "{id}"]` if not already present (matching macOS).

---

## 2. Windows `AgentHookTargets` & `IntegrationInstaller` (`crates/atlasterm-core/src/integrations/`)

1. **Four Supported Hook Targets (trait-injected `FileSystem` + environment + `%USERPROFILE%`):**
   - **`claude`:** `%CLAUDE_CONFIG_DIR%\settings.json` else `%USERPROFILE%\.claude\settings.json` → `hooks.SessionStart` (grouped `{"hooks": [{"type": "command", "command": "...", "timeout": 10}]}`).
   - **`codex`:** `%CODEX_HOME%\hooks.json` else `%USERPROFILE%\.codex\hooks.json` → `hooks.SessionStart` (grouped, note: `"Codex will ask you to trust this hook the next time it starts."`).
   - **`antigravity`:** `%USERPROFILE%\.gemini\config\hooks.json` → `atlasterm.PreInvocation` (ungrouped, `removes_empty_file: true`).
   - **`copilot`:** `%COPILOT_HOME%\hooks\atlasterm.json` else `%USERPROFILE%\.copilot\hooks\atlasterm.json` → `hooks.sessionStart` (`rootDefaults: {"version": 1}`, `removes_empty_file: true`, sets both `"powershell"` and `"bash"` command keys on the hook entry so Copilot CLI on Windows executes it whether configured for PowerShell or Bash!).
2. **Portable Windows Hook Command & Marker:**
   - Do **not** emit `/bin/sh` (`[ -n ... ]`, `exec`, `/dev/null`) syntax, because Windows agent CLIs invoke hooks via `cmd.exe` or `powershell.exe`.
   - Instead, because `atlas.exe --stdin-json` already checks `ATLASTERM_PANE` and suppresses output, emit a direct quoted executable invocation carrying the version marker as a trailing CLI flag `--hook-marker atlasterm-integration:<kind>:v1` (accepted and ignored by `atlas.exe`):
     ```text
     "C:\Users\...\AppData\Local\AtlasTerm\bin\atlas.exe" pane report-agent-session --agent claude --stdin-json --hook-marker atlasterm-integration:claude:v1
     ```
   - Recognise both `--hook-marker atlasterm-integration:<kind>:v<N>` and `# atlasterm-integration:<kind> v<N>` so upgrades/refreshes are idempotent.
   - Preserve any existing third-party hooks (`herdr`, `orca`, user hooks) untouched; write a `<file>.atlasterm-bak` backup once before the first edit; refuse and report cleanly if the target file contains malformed JSON; refresh moved `atlas.exe` paths automatically on app startup (`refresh_installed`).
3. **`AgentCLILocator`:**
   - Probes Windows `PATH` + `PATHEXT` (`.exe`, `.cmd`, `.bat`, `.ps1`) and common Windows user install locations (`%APPDATA%\npm`, `%LOCALAPPDATA%\Programs`, `%USERPROFILE%\.local\bin`, `%USERPROFILE%\.cargo\bin`) for `claude`, `codex`, `agy`, and `copilot`.

---

## 3. `atlas.exe` User `PATH` Installer (`crates/atlasterm-win/src/path_install.rs`)

1. Install/copy the running bundle's `atlas.exe` to `%LOCALAPPDATA%\AtlasTerm\bin\atlas.exe`.
2. Read `HKCU\Environment` `Path` (`REG_EXPAND_SZ` / `REG_SZ`), append `%LOCALAPPDATA%\AtlasTerm\bin` case-insensitively if not already present (never truncating or expanding existing `%VAR%` entries!), write back as `REG_EXPAND_SZ`, and broadcast `WM_SETTINGCHANGE` (`"Environment"`) with `SendMessageTimeoutW` so new Windows shells pick up `atlas` immediately without logging out.
3. Provide `status()`, `install()`, and `uninstall()` with unit tests against a trait-abstracted registry/filesystem seam.

---

## 4. `atlas integration` CLI & First-Launch Integration Offer Modal

1. **CLI Commands (work offline without the GUI running):**
   - `atlas integration status [--json]`
   - `atlas integration install <kind> [--json]`
   - `atlas integration install --detected [--yes] [--json]`
   - `atlas integration uninstall <kind> [--restore-backup] [--json]`
2. **Tauri Commands & First-Launch UI (`ui/src/shell/IntegrationOfferModal.tsx`):**
   - Expose Tauri commands `integrations_status`, `integrations_install`, `integrations_uninstall`, `atlas_path_status`, `atlas_path_install`, and `integrations_mark_offered`.
   - On startup, if any hook-capable agent CLI is detected on disk, not yet installed, and hasn't been offered before, present the **"Resume agent sessions later"** modal (`IntegrationOfferModal.tsx`) pre-checking detected CLIs with their target config paths, `Install` and `Not now` buttons, and persisting offered kinds so the user is never nagged twice.

---

## Acceptance & Verification

- In-memory filesystem tests cover install, idempotence, version upgrade, binary-path refresh, `.atlasterm-bak` backup creation/restore, malformed JSON safety, preservation of `herdr`/`orca` entries, and uninstall cleanup across all 4 targets (`claude`, `codex`, `antigravity`, `copilot`).
- Hook stdin parser tests cover per-agent JSON payloads, `--session-env`, missing `ATLASTERM_PANE` silent `0` exit, and invalid session ID rejection.
- `pwsh -NoProfile -File scripts/check.ps1` passes cleanly.
