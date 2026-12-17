import { describe, expect, it } from "vitest";
import { matchWindowsShortcut, type KeyEventLike } from "./keymap";
import { SHORTCUTS } from "./shortcuts";

/** Action rows of the docs/ARCHITECTURE.md section 4.5 table, in order. */
const ARCHITECTURE_ACTIONS = [
  "New tab",
  "Close pane / Close tab",
  "Focus pane in direction",
  "Next / previous tab",
  "Next / previous section",
  "Layout: 2 / 2 stacked / 3 / 4",
  "Expand session",
  "Rename tab",
  "Jump to next blocked agent",
  "Toggle sidebar / inspector",
  "Show commands (Inspector)",
  "Save selection as command",
  "New section / Open folder",
  "New agent / New worktree",
  "Sessions window",
  "Settings",
  "Copy / Paste / Paste selection",
  "Interrupt running process",
];

const ARROWS: Record<string, string> = {
  "←": "ArrowLeft",
  "→": "ArrowRight",
  "↑": "ArrowUp",
  "↓": "ArrowDown",
};

const CODES: Record<string, string> = {
  ",": "Comma",
  ".": "Period",
};

/** Expand one key token (`T`, `Enter`, `←`, `1…9`) into a key/code pair. */
function keyFor(token: string): { key: string; code?: string } | null {
  const t = token.trim();
  if (!t) return null;
  if (ARROWS[t]) return { key: ARROWS[t] };
  const range = /^(\d)\s*(?:…|\.\.\.)\s*\d$/.exec(t);
  if (range) return { key: range[1], code: `Digit${range[1]}` };
  if (/^\d$/.test(t)) return { key: t, code: `Digit${t}` };
  if (CODES[t]) return { key: t, code: CODES[t] };
  if (/^[A-Za-z]$/.test(t)) return { key: t.toLowerCase(), code: `Key${t.toUpperCase()}` };
  return { key: t };
}

/**
 * Parse a keys cell such as "Ctrl+Shift+W / Ctrl+Alt+W" or "Alt+← ↑ → ↓"
 * into every key event it describes.
 */
function eventsFor(keys: string): KeyEventLike[] {
  const events: KeyEventLike[] = [];
  const chords = keys
    .replace(/`/g, "")
    .split(/\s+[/·]\s+/)
    .map((c) => c.trim())
    .filter(Boolean);
  for (const chord of chords) {
    const mods = { ctrlKey: false, shiftKey: false, altKey: false };
    let rest = chord;
    for (;;) {
      const m = /^(Ctrl|Shift|Alt)\+/.exec(rest);
      if (!m) break;
      if (m[1] === "Ctrl") mods.ctrlKey = true;
      if (m[1] === "Shift") mods.shiftKey = true;
      if (m[1] === "Alt") mods.altKey = true;
      rest = rest.slice(m[0].length);
    }
    const tokens = /^\d\s*(…|\.\.\.)/.test(rest) ? [rest] : rest.split(/\s+/);
    for (const token of tokens) {
      const k = keyFor(token);
      if (k) events.push({ ...mods, ...k });
    }
  }
  return events;
}

describe("SHORTCUTS table", () => {
  it("has one row per ARCHITECTURE section 4.5 action row", () => {
    const actions = SHORTCUTS.map((row) => row.action);
    for (const action of ARCHITECTURE_ACTIONS) {
      expect(actions, `missing row: ${action}`).toContain(action);
    }
  });

  it("contains Settings / Ctrl+,", () => {
    const settings = SHORTCUTS.find((row) => row.action === "Settings");
    expect(settings).toBeDefined();
    expect(settings?.keys.replace(/`/g, "")).toBe("Ctrl+,");
    expect(settings?.shortcut).toBe("openSettings");
  });

  it("routes every row with a shortcut through matchWindowsShortcut to that action", () => {
    const routed = SHORTCUTS.filter((row) => row.shortcut);
    expect(routed.length).toBeGreaterThan(10);
    for (const row of routed) {
      const events = eventsFor(row.keys);
      expect(events.length, `could not parse keys for ${row.action}: ${row.keys}`).toBeGreaterThan(0);
      const types = events.map((e) => matchWindowsShortcut(e)?.type ?? null);
      expect(types, `${row.action} (${row.keys})`).toContain(row.shortcut);
    }
  });

  it("leaves copy/paste without a routed shortcut", () => {
    const copy = SHORTCUTS.find((row) => row.action === "Copy / Paste / Paste selection");
    expect(copy).toBeDefined();
    expect(copy?.shortcut).toBeUndefined();
  });

  it("uses the Windows chords, never plain terminal Ctrl chords", () => {
    for (const row of SHORTCUTS) {
      for (const event of eventsFor(row.keys)) {
        if (event.ctrlKey && !event.shiftKey && !event.altKey) {
          // Only Ctrl+Tab and Ctrl+, are allowed as plain Ctrl chords.
          expect(["Tab", ","], `${row.action}: ${row.keys}`).toContain(event.key);
        }
      }
    }
  });
});
