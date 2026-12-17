# 04 — Settings Window, First-Run EULA Gate, Default Folder & `AtlasSuite` Updates (Phase 6A)

**Goal:** Complete macOS Specs 08, 15, 28, first-launch Default Folder prompt, and the Atlas Suite first-run License Agreement gate (`v2.0.6` parity): durable `config.json` preferences, live settings reactivity across open panes, `Settings` window/modal (`Ctrl+,`), EULA gate + About dialog, and non-intrusive `AtlasSuite` `versions.json` update checking + `scripts/sync-suite.ps1`.

**Reference:** `C:\workspaces\AtlasTerm\Sources\AtlasTerm\Settings\`, `Sources\AtlasTerm\App\LicenseGate.swift`, `Sources\AtlasTerm\Screens\DefaultFolderSheet.swift`, `Sources\AtlasTermKit\Update\`, and `docs\RELEASING.md`.

**Depends on:** `01-mac-v206-drift-sync.md`, `03-agent-hooks-and-path-install.md`.

---

## 1. Durable Preferences Store (`%LOCALAPPDATA%\AtlasTerm\config.json`)

1. Implement `AppConfig` + `ConfigStore` in `crates/atlasterm-core/src/config/` (atomic temp-file + rename write, tolerant defaults when keys are missing):
   - `eula_accepted_version: u32` (default `0`; current required version `1`)
   - `default_folder: Option<String>` (`None` until first-launch prompt answered; falls back to `%USERPROFILE%` with `is_default_folder_missing` flag when saved path disappears)
   - `default_shell_id: Option<String>`
   - `appearance: AppearanceMode` (`System` | `Light` | `Dark`, default `System`)
   - `terminal_theme: String` (`"match"` | `"atlas-dark"` | `"atlas-light"` | custom JSON theme ID from `%LOCALAPPDATA%\AtlasTerm\themes\*.json`)
   - `font_family: String` (default `"Cascadia Mono, Consolas, monospace"`), `font_size: u16` (default `13`, range `9..=28`)
   - `group_sessions_by_folder: bool` (default `false`)
   - `name_new_sessions: bool` (default `true`)
   - `shell_integration: bool` (default `true`), `log_command_output: bool` (default `true`), `command_output_limit_kb: usize` (`8` | `32` | `128`, default `32`)
   - `session_history_days: u32` (`30` | `90` | `365` | `0` = forever, default `90`)
   - `mouse: MousePreferences` (`report_mouse_to_apps`, `copy_on_select`, `middle_click_paste`, `right_click`, `allow_app_clipboard_write`, `warn_on_multiline_paste`)
   - `update_automatically_check: bool` (default `true`), `update_skipped_version: Option<String>`, `update_last_check_unix: Option<f64>`
   - `offered_integrations: Vec<String>`
   - `agent_launch_overrides: HashMap<String, Vec<String>>`
2. Support custom user agent manifest overrides in `%LOCALAPPDATA%\AtlasTerm\agents\*.json` (winning over bundled manifests by `id` on reload) and custom terminal themes in `%LOCALAPPDATA%\AtlasTerm\themes\*.json`.

---

## 2. First-Run Atlas Suite EULA Gate, About Dialog & Default Folder Prompt

1. **License Agreement Gate (`LicenseGateModal.tsx`):**
   - On launch, before spawning any ConPTY shell or showing other prompts, if `eula_accepted_version < 1` (unless `--accept-eula` CLI arg or `ATLASTERM_ACCEPT_EULA=1` env var is set for automated tests), show a blocking modal presenting the Atlas Suite End User License Agreement with **Agree** (persists `eula_accepted_version = 1` and proceeds to launch) and **Quit** (closes the app immediately without spawning shells).
   - Add an **About AtlasTerm** modal accessible from Toolbar/Settings showing app version, EULA text, and third-party acknowledgements (`xterm.js` MIT, `Tauri` MIT/Apache-2.0, `windows-rs` MIT/Apache-2.0, `rusqlite` MIT).
2. **First-Launch Default Folder Prompt (`DefaultFolderModal.tsx`):**
   - Immediately after EULA acceptance on a fresh install (`default_folder == None`), prompt `"Choose the folder AtlasTerm starts in"` with **Choose…** (native folder picker command) and **Use Home** (`%USERPROFILE%`). Hold the first-launch Integration Offer modal until after this prompt closes.
   - If a previously saved `default_folder` no longer exists on disk, display a subtle one-line notice in the sidebar footer (`"Saved folder is missing; using Home."`) and fall back to `%USERPROFILE%`.

---

## 3. Settings UI (`Ctrl+,` — `General` · `Mouse` · `Agents` · `Shortcuts`)

Bind `Ctrl+,` in `keymap.ts` and a gear button in `Toolbar.tsx` to open Settings with four tabs:
1. **General:**
   - *Group sessions by folder automatically* (triggers folder reconciliation ~1 s after `OSC 7` cwd changes when enabled)
   - *Name new sessions as they are created* (auto-selects new session name inline in sidebar on creation)
   - *Default folder* (`Choose…` / `Reset to Home`) & *Default shell* picker (`Auto` + detected shells)
   - *Appearance* (`System` / `Light` / `Dark`), *Terminal theme* (`Match appearance` / `Atlas Dark` / `Atlas Light` / custom themes + *Open themes folder*), and *Font size* stepper (updates all open `xterm.js` instances live!)
   - *Shell integration* toggle, *Log command output* toggle, *Output kept per command* (`8 KB` / `32 KB` / `128 KB`), and *Show snippet* viewer (`PowerShell`, `Bash`, `Zsh`, `Fish` selectable monospaced text)
   - *Keep session history for* (`30 days` / `90 days` / `365 days` / `Forever`) + *Clear ended history…* (with confirmation)
   - *Automatically check for new versions* toggle + *Check for Updates…* button + *About AtlasTerm* button.
2. **Mouse:** All six `MousePreferences` controls (live-applied to `TerminalManager`, including OSC 52 `Ask` confirmation banner/modal on panes).
3. **Agents:**
   - `atlas` CLI `PATH` status + *Install / Reinstall `atlas` command* button (`path_install.rs`)
   - Hook integrations table (`Kind`, `Mechanism`, `Status`, `CLI`, `Config file`, `Install` / `Uninstall`, `Refresh`)
   - Per-agent launch command override editor + *Reload manifests* + *Open user manifests folder*.
4. **Shortcuts:** Read-only reference table of all Windows shortcuts from `docs/ARCHITECTURE.md`.

---

## 4. `AtlasSuite` Update Checker, 28pt Update Banner & Suite Sync (Spec 28)

1. **`crates/atlasterm-core/src/update/`:**
   - `AppVersion` parser/comparator (`1.0 == 1.0.0`, `2.0 > 1.9.9`, strips optional leading `v`).
   - `UpdateManifest`: tolerant ≤ 64 KB parser for `https://raw.githubusercontent.com/dogbewX/AtlasSuite/main/versions.json` (`schema <= 1`, slug `"atlasterm"`). For Windows builds, resolve the Windows download URL from `"windows"` (object `{ "installer": "...", "zip": "..." }` or URL string), `"exe"`, `"msi"`, or `"win_zip"` fields (falling back gracefully to `"no update"` when no Windows artifact URL is published yet).
   - `UpdatePolicy`: strict allow-list requiring `https://github.com/dogbewX/AtlasSuite/` (no userinfo, no custom port) and `remote > current`.
   - `UpdateChecker`: `.launch` (5 s after startup), `.scheduled` (every 24 h, 1 h backoff on failure), and `.manual` (`Check for Updates…`, ignores skipped version). Never auto-checks in debug builds (`cfg!(debug_assertions)`) or when `update_automatically_check == false`.
2. **UI (`UpdateBanner.tsx` & Launch/Manual Update Dialog):**
   - Slim 28pt row above `TabBar` (`"AtlasTerm <version> is available."` · **Download** (opens URL in default browser only — never self-downloads/installs) · `×` dismiss until next launch).
3. **`scripts/sync-suite.ps1`:**
   - Windows PowerShell counterpart to macOS `scripts/sync-suite.sh`: merges Windows release artifacts into `dogbewX/AtlasSuite` under `releases/windows/atlasterm/` and updates only Windows fields on `apps.atlasterm` in `versions.json`, **never touching `releases/mac/` or any other app's entries**; includes `-DryRun`.

---

## Acceptance & Verification

- Unit tests cover `AppConfig` persistence, `AppVersion`, `UpdateManifest` (Windows + Mac coexistence), `UpdatePolicy` URL allow-list, `UpdateChecker` cadence/skip rules with a fake clock, EULA gate state transitions, and custom manifest override precedence.
- `pwsh -NoProfile -File scripts/check.ps1` passes cleanly.
