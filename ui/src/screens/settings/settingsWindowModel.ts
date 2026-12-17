/**
 * Pure helpers for the Settings window (no DOM, no Tauri) so they can be unit tested.
 */

import type { IntegrationStatus } from "../../store/integrationTypes";
import type { SettingsTab, SnippetKind } from "../../store/settingsTypes";

export const SETTINGS_TABS: { id: SettingsTab; label: string }[] = [
  { id: "general", label: "General" },
  { id: "mouse", label: "Mouse" },
  { id: "agents", label: "Agents" },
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
