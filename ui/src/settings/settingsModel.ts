/**
 * Pure settings helpers (no DOM, no Tauri) shared by the settings store, the launch gate,
 * the Settings window and TerminalManager.
 */

import type {
  AppClipboardWrite,
  AppearanceMode,
  LaunchPhase,
  LaunchState,
  MousePreferencesConfig,
  UpdateCheckResult,
  UpdateInfo,
} from "../store/settingsTypes";
import type { MousePreferences } from "../terminal/MousePreferences";

export type EffectiveAppearance = "dark" | "light";

/**
 * Which screen the main window shows. `null` while the launch state is still loading.
 * The EULA always wins; then the first-launch Default Folder prompt; then the shell.
 */
export function computeLaunchPhase(
  launch: Pick<LaunchState, "eula_accepted" | "phase"> | null | undefined,
): LaunchPhase | null {
  if (!launch) {
    return null;
  }
  if (!launch.eula_accepted || launch.phase === "eula") {
    return "eula";
  }
  if (launch.phase === "defaultFolder") {
    return "defaultFolder";
  }
  return "ready";
}

export function resolveAppearance(
  mode: AppearanceMode,
  prefersDark: boolean,
): EffectiveAppearance {
  if (mode === "light" || mode === "dark") {
    return mode;
  }
  return prefersDark ? "dark" : "light";
}

export const MIN_FONT_SIZE = 9;
export const MAX_FONT_SIZE = 28;

export function clampFontSize(n: number): number {
  if (!Number.isFinite(n)) {
    return 13;
  }
  return Math.min(MAX_FONT_SIZE, Math.max(MIN_FONT_SIZE, Math.round(n)));
}

export interface LabeledOption<T> {
  value: T;
  label: string;
}

export const OUTPUT_LIMIT_OPTIONS: LabeledOption<number>[] = [
  { value: 8, label: "8 KB" },
  { value: 32, label: "32 KB" },
  { value: 128, label: "128 KB" },
];

export const HISTORY_OPTIONS: LabeledOption<number>[] = [
  { value: 30, label: "30 days" },
  { value: 90, label: "90 days" },
  { value: 365, label: "365 days" },
  { value: 0, label: "Forever" },
];

/** `config.json` mouse preferences (snake_case) to the TerminalManager shape. */
export function mapMouse(cfg: MousePreferencesConfig): MousePreferences {
  return {
    reportMouseToApps: cfg.report_mouse_to_apps,
    copyOnSelect: cfg.copy_on_select,
    middleClickPaste: cfg.middle_click_paste,
    rightClick: cfg.right_click,
    allowAppClipboardWrite: cfg.allow_app_clipboard_write,
    warnOnMultilinePaste: cfg.warn_on_multiline_paste,
  };
}

// -----------------------------------------------------------------------------
// OSC 52
// -----------------------------------------------------------------------------

export const OSC52_MAX_BYTES = 1024 * 1024;

export type Osc52Request = { kind: "write"; text: string } | { kind: "query" };

const BASE64_RE = /^[A-Za-z0-9+/]*={0,2}$/;

function decodeBase64(input: string): Uint8Array | null {
  const compact = input.replace(/[\r\n]/g, "");
  if (!BASE64_RE.test(compact)) {
    return null;
  }
  const unpadded = compact.replace(/=+$/, "");
  if (unpadded.length % 4 === 1) {
    return null;
  }
  // Reject before decoding anything that cannot fit in the cap.
  if (Math.floor((unpadded.length * 3) / 4) > OSC52_MAX_BYTES) {
    return null;
  }
  const padded = unpadded + "=".repeat((4 - (unpadded.length % 4)) % 4);
  let binary: string;
  try {
    binary = atob(padded);
  } catch {
    return null;
  }
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

/**
 * Parses an OSC 52 payload `<targets>;<base64>`. `?` is a clipboard read (never answered).
 * Invalid base64, or more than 1 MiB decoded, gives `null`.
 */
export function parseOsc52(data: string): Osc52Request | null {
  const sep = data.indexOf(";");
  if (sep < 0) {
    return null;
  }
  const payload = data.slice(sep + 1);
  if (payload === "?") {
    return { kind: "query" };
  }
  if (payload.length === 0) {
    return null;
  }
  const bytes = decodeBase64(payload);
  if (!bytes || bytes.byteLength > OSC52_MAX_BYTES) {
    return null;
  }
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
  return { kind: "write", text };
}

export function osc52Action(pref: AppClipboardWrite): "write" | "ask" | "ignore" {
  switch (pref) {
    case "always":
      return "write";
    case "never":
      return "ignore";
    default:
      return "ask";
  }
}

// -----------------------------------------------------------------------------
// Mouse reporting
// -----------------------------------------------------------------------------

/** DECSET private modes that turn on mouse tracking or change its encoding. */
export const MOUSE_MODES: readonly number[] = [9, 1000, 1001, 1002, 1003, 1005, 1006, 1015, 1016];

export function splitMouseModes(params: number[]): { mouse: number[]; other: number[] } {
  const mouse: number[] = [];
  const other: number[] = [];
  for (const p of params) {
    (MOUSE_MODES.includes(p) ? mouse : other).push(p);
  }
  return { mouse, other };
}

/** Written to every terminal when "Send mouse events to applications" turns off. */
export const MOUSE_RESET_SEQUENCE = "\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l";

// -----------------------------------------------------------------------------
// Update notice copy
// -----------------------------------------------------------------------------

export function updateBannerText(version: string): string {
  return `AtlasTerm ${version} is available.`;
}

export function updateDialogText(
  info: Pick<UpdateInfo, "version" | "current" | "released">,
): { title: string; body: string } {
  const released = info.released ? ` Released ${info.released}.` : "";
  return {
    title: `AtlasTerm ${info.version} is available`,
    body: `You have ${info.current}.${released}`,
  };
}

export function upToDateText(current: string): string {
  return `AtlasTerm ${current} is the newest version.`;
}

export const UPDATE_CHECK_FAILED_TEXT =
  "Could not check for updates. Check your internet connection and try again.";

/** Inline text for a manual check result; `null` when the dialog shows instead. */
export function manualCheckResultText(result: UpdateCheckResult): string | null {
  switch (result.status) {
    case "upToDate":
      return upToDateText(result.current);
    case "failed":
      return UPDATE_CHECK_FAILED_TEXT;
    default:
      return null;
  }
}
