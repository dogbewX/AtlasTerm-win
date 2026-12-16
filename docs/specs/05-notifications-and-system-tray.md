# 05 — Notifications, System Tray & Blocked Badge (Phase 6B)

**Goal:** Deliver macOS Specs 06 and 09 parity on Windows: smart agent attention notifications (`→ blocked` and `→ done` only when you aren't looking at that pane), stackable in-app toasts, Windows native Toast notifications when unfocused/minimized, audio cues, taskbar blocked count indicator, and a Windows System Tray icon with quick-jump agent menu.

**Reference:** `C:\workspaces\AtlasTerm\docs\specs\06-notifications.md`, `09-menu-bar.md`, and `Sources\AtlasTerm\Notify\Notifier.swift`.

**Depends on:** `02-ipc-router-and-atlas-cli.md`, `04-settings-eula-and-updates.md`.

---

## 1. Pure `NotificationPolicy` (`crates/atlasterm-core/src/notify/`)

1. Implement deterministic, unit-tested `NotificationPolicy`:
   - Fires only on agent state transitions **`→ Blocked`** (`"<Agent> needs you"`) and **`→ Done`** (`"<Agent> finished"`), body = `"<Section name> · <reason>"`.
   - **Focus suppression:** Never notify for the focused pane when the main `AtlasTerm` window is focused and visible.
   - **Flip-back delay:** Configurable delay (default `1500 ms`); if the pane leaves `Blocked`/`Done` or becomes focused before the timer elapses, suppress the notification.
   - **Per-pane coalescing:** At most 1 notification per pane per `10 s`.
   - **Preferences (stored in `AppConfig` and surfaced in Settings ▸ Notifications tab):**
     - `notify_blocked: bool` (default `true`), `notify_done: bool` (default `true`)
     - `notification_style: NotificationStyle` (`Auto` [in-app toast when window active, Windows Toast when window unfocused/minimized] | `ToastOnly` | `SystemOnly` | `Both` | `Off`, default `Auto`)
     - `notify_delay_ms: u64` (default `1500`)
     - `sound_enabled: bool` (default `true`), `sound_muted_agents: Vec<String>`
     - Honour `ATLASTERM_DISABLE_SOUND=1` environment variable to silence all sounds (for tests/CI).

---

## 2. In-App Toast Stack, Windows Native Notifications & Audio Cues

1. **Unified `Notifier` Service in `atlasterm-app`:**
   - Single entry point `Notifier::show(title, body, sound, pane_id, source)` used by both `AgentMonitorService` state transitions and `APIRouter`'s `notification.show` (`atlas notify`).
2. **In-App Toast Stack (`ui/src/shell/ToastStack.tsx`):**
   - Renders bottom-right above the status bar, stacking up to 3 active toasts, auto-dismissing after 5 s, showing `source` badge when triggered via CLI/API, and focusing the target section/tab/pane on click.
3. **Windows System Toast & Audio:**
   - When `AtlasTerm` is minimized/unfocused (or style is `SystemOnly`/`Both`), dispatch a Windows native toast notification (via WinRT `ToastNotificationManager` / PowerShell-free Win32/WinRT API in `atlasterm-win` with graceful no-op fallback in unpackaged dev runs if AUMID is unregistered). Clicking the toast restores/activates the main window and focuses `pane_id`.
   - Play subtle Windows system audio cues (`MessageBeep` / `PlaySoundW` alias for `done` vs `request`) when `sound_enabled` and `ATLASTERM_DISABLE_SOUND != "1"`.
   - Settings ▸ Notifications adds a **Send test notification** button.

---

## 3. Windows System Tray & Blocked Count Indicator (Spec 09)

1. **System Tray (`crates/atlasterm-app/src/tray.rs`):**
   - Enable Tauri v2 `tray-icon` feature on `tauri`.
   - Build a System Tray icon whose tooltip shows live summary counts (`"AtlasTerm — 1 blocked · 2 working"` or `"AtlasTerm — idle"`).
   - Dynamic tray context menu rebuilt on agent state changes:
     - Status summary header (`"<B> blocked · <D> done · <W> working"`, disabled info item)
     - Up to 10 active agent items grouped worst-first (`Blocked`, `Done`, `Working`, `Idle`) — clicking any agent activates the main window and focuses that pane
     - `Jump to Next Blocked` (enabled when `blocked > 0`)
     - Separator
     - `New Agent…`, `Open AtlasTerm`, `Settings…`, `Quit AtlasTerm`.
   - Left-clicking the tray icon restores and focuses the main window (or jumps directly to the next blocked agent if already visible).
2. **Keep Running in Tray Preference:**
   - Add `keep_running_in_tray: bool` (default `false`) in Settings ▸ General: when enabled, clicking the main window's close (`×`) hides it to the tray while ConPTY agents keep running; `Quit AtlasTerm` (from tray or menu) performs full shutdown.
3. **Window / Taskbar Blocked Indicator:**
   - Reflect blocked agent count in the main window title prefix (`"[● 2] AtlasTerm — ..."` when `blocked > 0`) and Tauri window badge/overlay attention state (`request_user_attention(Informational)` on new background `Blocked` transition).

---

## Acceptance & Verification

- Unit tests cover `NotificationPolicy` (focused pane suppression, inactive window trigger, 1.5 s flip-back cancellation, 10 s coalescing, muted agent kinds, `ATLASTERM_DISABLE_SOUND=1`), tray menu model ordering, and `notification.show` RPC integration.
- `pwsh -NoProfile -File scripts/check.ps1` passes cleanly.
