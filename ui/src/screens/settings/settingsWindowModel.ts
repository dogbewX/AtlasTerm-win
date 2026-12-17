/**
 * Pure helpers for the Settings window (no DOM, no Tauri) so they can be unit tested.
 */

import type { IntegrationStatus } from "../../store/integrationTypes";
import type { NotificationStyle, SettingsTab, SnippetKind } from "../../store/settingsTypes";

export const SETTINGS_TABS: { id: SettingsTab; label: string }[] = [
  { id: "general", label: "General" },
  { id: "mouse", label: "Mouse" },
  { id: "agents", label: "Agents" },
  { id: "notifications", label: "Notifications" },
  { id: "shortcuts", label: "Shortcuts" },
];

/** `?tab=` / `settings-window-tab` payload to a tab id; anything unknown is `general`. */
export function parseSettingsTab(raw: string | null | undefined): SettingsTab {
  const match = SETTINGS_TABS.find((t) => t.id === raw);
  return match ? match.id : "general";
}

export const SNIPPET_KINDS: { id: SnippetKind; label: string }[] = [
  { id: "powershell", label: "PowerShell" },
  { id: "bash", label: "Bash" },
  { id: "zsh", label: "Zsh" },
  { id: "fish", label: "Fish" },
];

/** Shortens a path to at most `max` characters by replacing its middle with `…`. */
export function middleTruncate(text: string, max = 56): string {
  if (max < 5 || text.length <= max) {
    return text;
  }
  const keep = max - 1;
  const head = Math.ceil(keep / 2);
  const tail = Math.floor(keep / 2);
  return `${text.slice(0, head)}…${text.slice(text.length - tail)}`;
}

/** Windows path equality: case-insensitive, `\` = `/`, trailing separators ignored. */
export function samePath(a: string | null | undefined, b: string | null | undefined): boolean {
  if (!a || !b) {
    return false;
  }
  const norm = (p: string) => p.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
  return norm(a) === norm(b);
}

/** Hook table `Status` cell: `installed vN` / `not installed` / `—`. */
export function integrationStatusText(status: IntegrationStatus): string {
  if (status.mechanism !== "hook") {
    return "—";
  }
  if (!status.installed) {
    return "not installed";
  }
  return status.version != null ? `installed v${status.version}` : "installed";
}

export function integrationCliText(status: IntegrationStatus): string {
  return status.cliPath ? "found" : "not found";
}

/** The override argv as the text shown in its input. */
export function overrideToText(argv: string[] | undefined): string {
  return argv && argv.length > 0 ? argv.join(" ") : "";
}

export const CLEAR_HISTORY_CONFIRM_TEXT =
  "Remove all ended sessions from history? Running sessions are kept.";

export const NOTIFICATION_STYLE_OPTIONS: { value: NotificationStyle; label: string }[] = [
  { value: "auto", label: "Auto" },
  { value: "toast_only", label: "In-app only" },
  { value: "system_only", label: "System only" },
  { value: "both", label: "Both" },
  { value: "off", label: "Off" },
];

export const MAX_NOTIFY_DELAY_MS = 10_000;

/** Parses the delay input into an integer in `0..=MAX_NOTIFY_DELAY_MS`; `null` when not a number. */
export function clampNotifyDelay(raw: string | number): number | null {
  const value = typeof raw === "number" ? raw : Number(raw.trim());
  if (!Number.isFinite(value) || (typeof raw === "string" && raw.trim() === "")) {
    return null;
  }
  return Math.min(MAX_NOTIFY_DELAY_MS, Math.max(0, Math.round(value)));
}

/** Adds or removes `id` from the muted list (case-insensitive), keeping the other entries. */
export function toggleMutedAgent(list: readonly string[], id: string, muted: boolean): string[] {
  const rest = list.filter((entry) => entry.toLowerCase() !== id.toLowerCase());
  return muted ? [...rest, id] : rest;
}

export function isAgentMuted(list: readonly string[], id: string): boolean {
  return list.some((entry) => entry.toLowerCase() === id.toLowerCase());
}
