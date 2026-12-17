# 10 — Native Win32 + Direct2D `Sessions` Window, `Settings` Window, EULA Gate & Modals

**Goal:** Implement the secondary native Win32 + Direct2D/DirectWrite windows (`Sessions` and `Settings`) and all blocking/action modal dialogs with 100% macOS `v2.0.6` parity—zero WebView2, zero external dependencies.

**Depends on:** `09-native-main-shell-and-tauri-removal.md`.

---

## 1. First-Run Gates & Action Modals (Rendered in Main `HWND` Modal Layer)

1. **First-Run Atlas Suite License Agreement (`LicenseGateModal`):**
   - When `!app_state.eula_ok()`, block shell spawning and present the full scrollable Atlas Suite EULA text (`atlasterm_core::eula`) with **Agree** (saves `eula_accepted_version = 1` to `config.json` and proceeds) and **Quit** (`PostQuitMessage(0)` without spawning any ConPTY process).
   - **About AtlasTerm** modal (from `Help ▸ About AtlasTerm` or `Settings ▸ General`): displays app name, version, EULA text, and accurate native third-party acknowledgements (`windows-rs` MIT/Apache-2.0, `vt100` MIT, `rusqlite` MIT — no Tauri or `xterm.js` entries).
2. **First-Launch Default Folder Modal (`DefaultFolderModal`):**
   - Shown right after EULA acceptance on a fresh install (`default_folder == None`): `"Choose the folder AtlasTerm starts in"` with **Choose…** (`atlasterm_win::shell_ui::pick_folder(Some(hwnd), ...)`) and **Use Home** (`%USERPROFILE%`). Holds the Integration Offer modal until resolved.
3. **First-Launch Integration Offer Modal (`IntegrationOfferModal`):**
   - `"Resume agent sessions later"` listing detected hook-capable CLIs (`claude`, `codex`, `antigravity`, `copilot`) pre-checked with target config file paths, **Install** and **Not now** buttons, persisting offered kinds in `config.json`.
4. **Core Workflow Modals:**
   - **`New Section…` (`Ctrl+Shift+N` / `Ctrl+Shift+O` / Explorer folder drop):** Name input, *Use default folder* vs *Choose folder…* (`IFileOpenDialog`), `Create` (`Enter`) / `Cancel` (`Esc`).
   - **`Remove Section…`:** Move `N` sessions to target section picker vs *Close them*, plus saved-commands *Move to All* vs *Delete with section*.
   - **`New Agent…` (`Ctrl+Alt+N`):** Agent manifest picker (17 manifests + Plain Shell), optional custom label, placement picker (`New tab` / `Split right` / preselected empty grid `Slot N`), working directory, optional initial prompt, live launch-command preview, `Launch` / `Cancel`.
   - **`New Worktree…` (`Ctrl+Alt+G`) & `Remove Worktree…`:** Repo picker, branch input (auto-suggested `agent/<kind>-<yyyymmdd-hhmm>`), base branch, optional launch agent, `.atlasterm.yaml` bootstrap checkbox + collapsible plan preview (`copy`/`link`/`setup`); `Remove Worktree…` dirty-file warning + *Force (discard uncommitted changes)* checkbox.
   - **Terminal Safety Prompts:** `Multiline Paste` confirmation (`Paste N lines?` → `Paste` / `Paste as one line` / `Cancel` + `Don't ask again`), `OSC 52` clipboard write prompt (`Allow` / `Always` / `Never`), and `Update Available` dialog (`Download` / `Later` / `Skip This Version`).

---

## 2. Native Secondary `Sessions` Window (`Ctrl+Alt+H` — Dedicated Win32 `HWND`)

1. Opens (or brings to front if already open) a standalone 960×540 native Win32 + Direct2D window (`"AtlasTerm — Sessions"`):
   - **Toolbar:** Segmented **`Sessions · Commands`** switch; search input (`title · summary · cwd · session id` or `command · output`); `Agent` filter dropdown; `Section` filter dropdown; segmented `Scope` (`Open · Today · 7 days · 30 days · All`, default `7 days`); `Resumable only` toggle.
   - **`Sessions` Table:** Sortable columns (`Agent` with status dot, `Title`, `Workspace`, `Branch`, `Started`, `Last active`, `State`, `Resumable`, optional `Panel` toggled via header right-click menu and persisted in `config.json`). Open rows sort first; selected row displays full details (`cwd`, `session id`, `resume command`, `launch command`, `summary`, `Panel`) in the bottom detail pane.
   - **Interactions:** `Enter` or double-click focuses an open session or resumes an ended one in its workspace; right-click native `HMENU` offers `Resume in New Tab`, `Resume Split Right`, `Focus Pane`, `Copy Resume Command`, `Copy Session ID`, `Reveal Folder in Explorer`, `Rename…`, and `Forget` (with confirmation).
   - **Layout Slot Pick Mode:** When opened from an empty grid slot's *Past session…*, displays top pick banner (`"Choose a session for slot N"` + `Cancel`), enables `Resumable only`, dims non-resumable rows with reason tooltip, fills the target slot on pick, and closes if opened for that pick.
   - **`Commands` Tab:** Search input + virtualized table (`Time`, `Session`, `Folder`, `Command`, `Exit`, `Duration`, newest first) with selected command's monospaced selectable output preview below and double-click / right-click `Insert at Prompt` / `Run Again` / `Run in New Tab` / `Save as Command…` targeting the main window's focused pane.

---

## 3. Native Secondary `Settings` Window (`Ctrl+,` — Dedicated Win32 `HWND`)

Opens (or brings to front) a standalone 760×520 native Win32 + Direct2D window (`"AtlasTerm — Settings"`) with live persistence to `ConfigStore` (`%LOCALAPPDATA%\AtlasTerm\config.json`):
1. **General:** Auto-group sessions by folder, Name new sessions on create, Keep running in system tray on close, Default folder (`Choose…` / `Reset to Home`), Default shell picker, Appearance (`System` / `Light` / `Dark`), Terminal theme (`Match appearance` / `Atlas Dark` / `Atlas Light` / custom JSON themes + `Open themes folder`), Font family & Font size (`-` / `+` stepper, live-rebuilding DirectWrite terminal cell metrics on all open panes!), Shell integration toggles + output limit (`8`/`32`/`128` KB) + `Show snippet` modal (`PowerShell`, `Bash`, `Zsh`, `Fish`), Session history retention (`30`/`90`/`365` days / `Forever` + `Clear ended history…`), and Automatic update check toggle + `Check for Updates…` + `About AtlasTerm`.
2. **Mouse:** Send mouse events to apps, Copy on select (`Off` / `Selection buffer` / `Clipboard`), Middle-click paste source, Right-click action (`Menu` / `Paste`), OSC 52 clipboard write policy (`Ask` / `Always` / `Never`), Warn on multiline paste.
3. **Notifications:** Notify on `Blocked`, Notify on `Done`, Style (`Auto` / `In-app Toast` / `Windows Toast` / `Both` / `Off`), Flip-back delay, Sound enabled, Per-agent sound mute checkboxes, and `Send test notification`.
4. **Agents:** `atlas.exe` `PATH` status + `Install / Reinstall atlas command` button, 4-target Hook Integrations table (`Kind`, `Mechanism`, `Status`, `CLI`, `Config file`, `Install` / `Uninstall`, `Refresh`), per-agent launch command override editor, `Reload manifests`, and `Open user manifests folder`.
5. **Shortcuts:** Scrollable read-only reference table of all Windows keyboard shortcuts.

---

## Acceptance & Verification

- Pure-Rust view-model & state tests cover all modal flows (EULA gating, Default Folder, Integration Offer, New/Remove Section, New Agent, New/Remove Worktree, Multiline Paste, OSC 52), `Sessions` table filtering/sorting/slot-pick rules, and `Settings` live mutation propagation.
- `pwsh -NoProfile -File scripts/check.ps1` passes cleanly.
