/// <reference types="vite/client" />
/**
 * Settings window (spec 04, Requirement 35/36): route, tabs and the General,
 * Mouse, Agents and Shortcuts tab contents.
 *
 * Vitest runs in the node environment with no DOM, so these tests render the
 * components to static HTML with `react-dom/server`. Effects never run, so the
 * markup reflects only the seeded store state. Zustand's server snapshot is its
 * *initial* state, so tests seed by mutating `getInitialState()` before render.
 */
import { createElement, type ComponentType } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppConfig, CustomTheme, LaunchState } from "../../store/settingsTypes";

// TerminalManager pulls in xterm addons that need a browser global; the
// settings window never creates a terminal, so a no-op stub is enough.
vi.mock("../../terminal/TerminalManager", () => ({
  terminalManager: new Proxy({}, { get: () => () => undefined }),
}));

const HOME = "C:\\Users\\User";

interface Seed {
  config?: Partial<AppConfig>;
  mouse?: Partial<AppConfig["mouse"]>;
  launch?: Partial<LaunchState>;
  customThemes?: CustomTheme[];
}

function stubWindow(search: string): void {
  const media = {
    matches: true,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
  };
  vi.stubGlobal("window", {
    location: { search, href: `http://localhost/index.html${search}` },
    matchMedia: () => media,
    addEventListener: () => {},
    removeEventListener: () => {},
  });
}

async function seedStore(seed: Seed): Promise<void> {
  const { useSettingsStore } = await import("../../store/settingsStore");
  const init = useSettingsStore.getInitialState();
  const launch: LaunchState = {
    eula_accepted: true,
    eula_version: 1,
    phase: "ready",
    default_folder: HOME,
    default_folder_missing: false,
    home: HOME,
    ...seed.launch,
  };
  const config: AppConfig = {
    ...init.config,
    eula_accepted_version: 1,
    default_folder: launch.default_folder,
    ...seed.config,
    mouse: { ...init.config.mouse, ...seed.mouse },
  };
  Object.assign(init, {
    loaded: true,
    windowKind: "settings",
    launch,
    config,
    customThemes: seed.customThemes ?? [],
  });
}

type Loader = () => Promise<unknown>;

async function render(loader: Loader, name: string, seed: Seed = {}, search = "?window=settings"): Promise<string> {
  stubWindow(search);
  await seedStore(seed);
  const mod = (await loader()) as Record<string, unknown>;
  const C = (mod[name] ?? mod.default) as ComponentType | undefined;
  expect(typeof C, `${name} must be exported (named or default)`).toBe("function");
  return renderToStaticMarkup(createElement(C as ComponentType));
}

const loadWindow: Loader = () => import("../SettingsWindow");
const loadGeneral: Loader = () => import("../settings/GeneralTab");
const loadMouse: Loader = () => import("../settings/MouseTab");
const loadAgents: Loader = () => import("../settings/AgentsTab");
const loadShortcuts: Loader = () => import("../settings/ShortcutsTab");

/** Visible text with tags stripped and the common HTML entities decoded. */
function text(html: string): string {
  return html
    .replace(/<[^>]+>/g, " ")
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#x27;|&#39;/g, "'")
    .replace(/\s+/g, " ");
}

/** True when `label` is the whole text of some element (button, option, label…). */
function hasItem(html: string, label: string): boolean {
  const escaped = label
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`>\\s*${escaped}\\s*<`).test(html);
}

/** The opening tag of the `<button>` whose content contains `label`. */
function buttonTag(html: string, label: string): string | null {
  const re = /<button\b[^>]*>(?:(?!<\/button>)[\s\S])*?<\/button>/g;
  for (const m of html.matchAll(re)) {
    if (text(m[0]).includes(label)) {
      return /^<button\b[^>]*>/.exec(m[0])?.[0] ?? null;
    }
  }
  return null;
}

beforeEach(() => {
  vi.resetModules();
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("main.tsx routing and stylesheet", () => {
  // Raw sources via Vite (no @types/node in this project); missing files are absent keys.
  const sources = import.meta.glob<string>(
    ["../../main.tsx", "../SettingsWindow.tsx", "../../styles/settings.css"],
    { query: "?raw", import: "default", eager: true },
  );

  it("routes ?window=settings to screens/SettingsWindow", () => {
    const main = sources["../../main.tsx"] ?? "";
    expect(main).toMatch(/from\s+["']\.\/screens\/SettingsWindow["']/);
    expect(main).toMatch(/["']settings["']/);
    expect(main).toMatch(/<SettingsWindow\b/);
    // The Sessions window route keeps working.
    expect(main).toMatch(/<SessionsWindow\b/);
  });

  it("has styles/settings.css imported by SettingsWindow.tsx", () => {
    const css = sources["../../styles/settings.css"];
    expect(css, "ui/src/styles/settings.css must exist").toBeTypeOf("string");
    expect((css ?? "").trim().length).toBeGreaterThan(0);
    const win = sources["../SettingsWindow.tsx"] ?? "";
    expect(win).toMatch(/import\s+["']\.\.\/styles\/settings\.css["']/);
  });
});

describe("SettingsWindow", () => {
  it("renders the four tabs in order", async () => {
    const html = await render(loadWindow, "SettingsWindow");
    const labels = ["General", "Mouse", "Agents", "Shortcuts"];
    for (const l of labels) {
      expect(hasItem(html, l), `tab ${l}`).toBe(true);
    }
    const t = text(html);
    const idx = labels.map((l) => t.indexOf(l));
    expect([...idx].sort((a, b) => a - b)).toEqual(idx);
  });

  it("opens on General without a tab param", async () => {
    const html = text(await render(loadWindow, "SettingsWindow"));
    expect(html).toContain("Group sessions by folder automatically");
    expect(html).not.toContain("Send mouse events to applications");
  });

  it("opens on the tab from the query param", async () => {
    const mouse = text(await render(loadWindow, "SettingsWindow", {}, "?window=settings&tab=mouse"));
    expect(mouse).toContain("Send mouse events to applications");
    expect(mouse).not.toContain("Group sessions by folder automatically");

    vi.resetModules();
    const shortcuts = text(
      await render(loadWindow, "SettingsWindow", {}, "?window=settings&tab=shortcuts"),
    );
    expect(shortcuts).toContain("Shortcuts cannot be changed.");
    expect(shortcuts).not.toContain("Group sessions by folder automatically");
  });

  it("falls back to General for an unknown tab param", async () => {
    const html = text(await render(loadWindow, "SettingsWindow", {}, "?window=settings&tab=bogus"));
    expect(html).toContain("Group sessions by folder automatically");
  });

  it("uses no emoji in its chrome", async () => {
    const html = await render(loadWindow, "SettingsWindow");
    expect(html).not.toMatch(/\p{Extended_Pictographic}/u);
  });
});

describe("GeneralTab", () => {
  it("lists the rows in spec order", async () => {
    const t = text(await render(loadGeneral, "GeneralTab"));
    const rows = [
      "Group sessions by folder automatically",
      "Name new sessions as they are created",
      "Default folder",
      "Default shell",
      "Appearance",
      "Terminal theme",
      "Font size",
      "Shell integration",
      "Log command output",
      "Output kept per command",
      "Show snippet",
      "Keep session history for",
      "Automatically check for new versions",
    ];
    const idx = rows.map((r) => t.indexOf(r));
    rows.forEach((r, i) => expect(idx[i], `missing row: ${r}`).toBeGreaterThanOrEqual(0));
    expect([...idx].sort((a, b) => a - b)).toEqual(idx);
  });

  it("shows the macOS captions", async () => {
    const t = text(await render(loadGeneral, "GeneralTab"));
    expect(t).toContain(
      "Sessions stay in the section they were created in; turn on to move them to a section whose default folder contains their current directory.",
    );
    expect(t).toContain("New sessions open with their name selected.");
    expect(t).toContain("Applies to new sessions.");
    expect(t).toContain("Checks once a day. Check for Updates… always works.");
  });

  it("offers the spec's choices", async () => {
    const html = await render(loadGeneral, "GeneralTab", {
      customThemes: [
        {
          id: "solar",
          theme: {
            name: "Solar Custom",
            variant: "dark",
            background: { r: 0, g: 0, b: 0 },
            foreground: { r: 255, g: 255, b: 255 },
            cursor: { r: 255, g: 255, b: 255 },
            selection: { r: 64, g: 64, b: 64 },
            ansi: Array.from({ length: 16 }, () => ({ r: 1, g: 2, b: 3 })),
          },
        },
      ],
    });
    for (const item of [
      "Auto",
      "System",
      "Light",
      "Dark",
      "Match appearance",
      "Atlas Dark",
      "Atlas Light",
      "Solar Custom",
      "8 KB",
      "32 KB",
      "128 KB",
      "30 days",
      "90 days",
      "365 days",
      "Forever",
    ]) {
      expect(hasItem(html, item), `choice ${item}`).toBe(true);
    }
  });

  it("has the action buttons", async () => {
    const html = await render(loadGeneral, "GeneralTab");
    for (const b of [
      "Choose…",
      "Reset to Home",
      "Open themes folder",
      "Show snippet",
      "Clear ended history…",
      "Check for Updates…",
      "About AtlasTerm",
    ]) {
      expect(buttonTag(html, b), `button ${b}`).not.toBeNull();
    }
  });

  it("shows the default folder path", async () => {
    const html = await render(loadGeneral, "GeneralTab", {
      launch: { default_folder: "C:\\work" },
    });
    const shown = text(html).replace(/\s+/g, "").includes("C:\\work") || html.includes('title="C:\\work"');
    expect(shown).toBe(true);
  });

  it("disables Reset to Home only when the folder is already Home", async () => {
    const atHome = await render(loadGeneral, "GeneralTab");
    expect(buttonTag(atHome, "Reset to Home")).toMatch(/\sdisabled(=""|\s|>)/);

    vi.resetModules();
    const elsewhere = await render(loadGeneral, "GeneralTab", {
      launch: { default_folder: "C:\\work" },
    });
    expect(buttonTag(elsewhere, "Reset to Home")).not.toMatch(/\sdisabled(=""|\s|>)/);
  });

  it("shows the current font size", async () => {
    const html = await render(loadGeneral, "GeneralTab", { config: { font_size: 17 } });
    expect(/>\s*17(\s*pt)?\s*</.test(html) || /value="17"/.test(html)).toBe(true);
  });

  const reflected: [string, Partial<AppConfig>][] = [
    ["group_sessions_by_folder", { group_sessions_by_folder: true }],
    ["name_new_sessions", { name_new_sessions: false }],
    ["appearance", { appearance: "dark" }],
    ["terminal_theme", { terminal_theme: "atlas-light" }],
    ["font_size", { font_size: 20 }],
    ["shell_integration", { shell_integration: false }],
    ["log_command_output", { log_command_output: false }],
    ["command_output_limit_kb", { command_output_limit_kb: 128 }],
    ["session_history_days", { session_history_days: 0 }],
    ["update_automatically_check", { update_automatically_check: false }],
  ];
  it.each(reflected)("reflects config.%s in its controls", async (_key, patch) => {
    const base = await render(loadGeneral, "GeneralTab");
    vi.resetModules();
    const changed = await render(loadGeneral, "GeneralTab", { config: patch });
    expect(changed).not.toEqual(base);
  });
});

describe("MouseTab", () => {
  it("shows all six preferences with Windows copy", async () => {
    const html = await render(loadMouse, "MouseTab");
    const t = text(html);
    for (const label of [
      "Send mouse events to applications",
      "Copy when text is selected",
      "Middle-click pastes",
      "Right-click",
      "Apps may write the clipboard (OSC 52)",
      "Warn before pasting multiple lines",
    ]) {
      expect(t, label).toContain(label);
    }
    expect(t).toContain("Hold Shift to select text while an app is using the mouse.");
    expect(t).toContain(
      "The selection buffer is separate from the clipboard; Ctrl+Shift+C still copies to the clipboard.",
    );
  });

  it("offers the spec's choices", async () => {
    const html = await render(loadMouse, "MouseTab");
    for (const item of [
      "Off",
      "To selection buffer",
      "To clipboard",
      "Nothing",
      "Selection buffer",
      "Clipboard",
      "Shows menu",
      "Pastes clipboard",
      "Ask",
      "Always",
      "Never",
    ]) {
      expect(hasItem(html, item), `choice ${item}`).toBe(true);
    }
  });

  it("does not mention macOS keys", async () => {
    const t = text(await render(loadMouse, "MouseTab"));
    expect(t).not.toMatch(/⌘|⌥|Option|Cmd\b|Command\+/);
  });

  const reflected: [string, Partial<AppConfig["mouse"]>][] = [
    ["report_mouse_to_apps", { report_mouse_to_apps: false }],
    ["copy_on_select", { copy_on_select: "clipboard" }],
    ["middle_click_paste", { middle_click_paste: "off" }],
    ["right_click", { right_click: "paste" }],
    ["allow_app_clipboard_write", { allow_app_clipboard_write: "never" }],
    ["warn_on_multiline_paste", { warn_on_multiline_paste: false }],
  ];
  it.each(reflected)("reflects mouse.%s in its controls", async (_key, patch) => {
    const base = await render(loadMouse, "MouseTab");
    vi.resetModules();
    const changed = await render(loadMouse, "MouseTab", { mouse: patch });
    expect(changed).not.toEqual(base);
  });
});

describe("AgentsTab", () => {
  it("has the hook table columns and manifest buttons", async () => {
    const html = await render(loadAgents, "AgentsTab");
    for (const col of ["Kind", "Mechanism", "Status", "CLI", "Config file"]) {
      expect(hasItem(html, col), `column ${col}`).toBe(true);
    }
    for (const b of ["Refresh", "Reload manifests", "Open user manifests folder"]) {
      expect(buttonTag(html, b), `button ${b}`).not.toBeNull();
    }
  });
});

describe("ShortcutsTab", () => {
  it("lists every SHORTCUTS row read-only with the footer", async () => {
    const html = await render(loadShortcuts, "ShortcutsTab");
    const { SHORTCUTS } = await import("../../keys/shortcuts");
    const t = text(html);
    expect(SHORTCUTS.length).toBeGreaterThan(0);
    for (const row of SHORTCUTS) {
      expect(t, row.action).toContain(row.action);
      expect(t, row.keys).toContain(row.keys);
    }
    expect(t).toContain("Shortcuts cannot be changed.");
    expect(html).not.toMatch(/<input\b|<select\b|<textarea\b/);
    expect(html).toMatch(/<table\b/);
  });

  it("lists Settings as Ctrl+,", async () => {
    const t = text(await render(loadShortcuts, "ShortcutsTab"));
    expect(t).toMatch(/Settings\s+Ctrl\+,/);
  });
});
