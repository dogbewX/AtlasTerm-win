import { describe, expect, it } from "vitest";
import * as model from "./settingsModel";
import {
  clampFontSize,
  computeLaunchPhase,
  HISTORY_OPTIONS,
  mapMouse,
  osc52Action,
  OUTPUT_LIMIT_OPTIONS,
  parseOsc52,
  resolveAppearance,
  splitMouseModes,
  updateBannerText,
  updateDialogText,
} from "./settingsModel";
import type { LaunchState, MousePreferencesConfig } from "../store/settingsTypes";

function launch(overrides: Partial<LaunchState>): LaunchState {
  return {
    eula_accepted: true,
    eula_version: 1,
    phase: "ready",
    default_folder: "C:\\Users\\dev",
    default_folder_missing: false,
    home: "C:\\Users\\dev",
    ...overrides,
  };
}

function utf8ToBase64(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let binary = "";
  for (const b of bytes) binary += String.fromCharCode(b);
  return btoa(binary);
}

describe("computeLaunchPhase", () => {
  it("maps the launch state table to the gate phase", () => {
    const table: Array<[Partial<LaunchState>, string]> = [
      [{ eula_accepted: false, phase: "eula" }, "eula"],
      [{ eula_accepted: true, phase: "defaultFolder" }, "defaultFolder"],
      [{ eula_accepted: true, phase: "ready" }, "ready"],
    ];
    for (const [state, expected] of table) {
      expect(computeLaunchPhase(launch(state))).toBe(expected);
    }
  });

  it("never lets an unaccepted EULA reach the shell", () => {
    expect(computeLaunchPhase(launch({ eula_accepted: false, phase: "ready" }))).toBe("eula");
    expect(
      computeLaunchPhase(launch({ eula_accepted: false, phase: "defaultFolder" })),
    ).toBe("eula");
  });
});

describe("resolveAppearance", () => {
  it("follows the OS preference for system", () => {
    expect(resolveAppearance("system", true)).toBe("dark");
    expect(resolveAppearance("system", false)).toBe("light");
  });

  it("uses explicit light and dark regardless of the OS preference", () => {
    expect(resolveAppearance("light", true)).toBe("light");
    expect(resolveAppearance("light", false)).toBe("light");
    expect(resolveAppearance("dark", true)).toBe("dark");
    expect(resolveAppearance("dark", false)).toBe("dark");
  });
});

describe("clampFontSize", () => {
  it("clamps to 9..28", () => {
    expect(clampFontSize(40)).toBe(28);
    expect(clampFontSize(28)).toBe(28);
    expect(clampFontSize(13)).toBe(13);
    expect(clampFontSize(9)).toBe(9);
    expect(clampFontSize(2)).toBe(9);
  });
});

function optionValue(o: unknown): number {
  if (typeof o === "number") return o;
  return (o as { value: number }).value;
}

function optionLabel(o: unknown): string | undefined {
  if (o && typeof o === "object" && "label" in o) {
    return (o as { label: string }).label;
  }
  return undefined;
}

describe("option lists", () => {
  it("OUTPUT_LIMIT_OPTIONS are 8, 32, 128 KB", () => {
    const options = OUTPUT_LIMIT_OPTIONS as readonly unknown[];
    expect(options.map(optionValue)).toEqual([8, 32, 128]);
    const labels = options.map(optionLabel);
    if (labels.every((l) => l !== undefined)) {
      expect(labels).toEqual(["8 KB", "32 KB", "128 KB"]);
    }
  });

  it("HISTORY_OPTIONS are 30, 90, 365 days and Forever", () => {
    const options = HISTORY_OPTIONS as readonly unknown[];
    expect(options.map(optionValue)).toEqual([30, 90, 365, 0]);
    const labels = options.map(optionLabel);
    if (labels.every((l) => l !== undefined)) {
      expect(labels).toEqual(["30 days", "90 days", "365 days", "Forever"]);
    }
  });
});

describe("mapMouse", () => {
  it("maps snake_case config to the terminal MousePreferences shape", () => {
    const cfg: MousePreferencesConfig = {
      report_mouse_to_apps: false,
      copy_on_select: "clipboard",
      middle_click_paste: "off",
      right_click: "paste",
      allow_app_clipboard_write: "always",
      warn_on_multiline_paste: false,
    };
    expect(mapMouse(cfg)).toEqual({
      reportMouseToApps: false,
      copyOnSelect: "clipboard",
      middleClickPaste: "off",
      rightClick: "paste",
      allowAppClipboardWrite: "always",
      warnOnMultilinePaste: false,
    });
  });

  it("maps the defaults", () => {
    const cfg: MousePreferencesConfig = {
      report_mouse_to_apps: true,
      copy_on_select: "selectionBuffer",
      middle_click_paste: "selectionBuffer",
      right_click: "contextMenu",
      allow_app_clipboard_write: "ask",
      warn_on_multiline_paste: true,
    };
    expect(mapMouse(cfg)).toEqual({
      reportMouseToApps: true,
      copyOnSelect: "selectionBuffer",
      middleClickPaste: "selectionBuffer",
      rightClick: "contextMenu",
      allowAppClipboardWrite: "ask",
      warnOnMultilinePaste: true,
    });
  });
});

describe("parseOsc52", () => {
  it("decodes a clipboard write", () => {
    expect(parseOsc52("c;aGVsbG8=")).toEqual({ kind: "write", text: "hello" });
  });

  it("treats ? as a query", () => {
    expect(parseOsc52("c;?")).toEqual({ kind: "query" });
  });

  it("returns null for invalid base64", () => {
    expect(parseOsc52("c;!!!not-base64!!!")).toBeNull();
  });

  it("returns null without a target separator", () => {
    expect(parseOsc52("aGVsbG8=")).toBeNull();
  });

  it("decodes UTF-8 text", () => {
    expect(parseOsc52(`c;${utf8ToBase64("héllo — wörld")}`)).toEqual({
      kind: "write",
      text: "héllo — wörld",
    });
  });

  it("accepts an empty target list", () => {
    expect(parseOsc52(";aGVsbG8=")).toEqual({ kind: "write", text: "hello" });
  });

  it("drops writes over 1 MiB decoded", () => {
    const big = btoa("a".repeat(1024 * 1024 + 3));
    expect(parseOsc52(`c;${big}`)).toBeNull();
  });
});

describe("osc52Action", () => {
  it("maps all three preferences", () => {
    expect(osc52Action("always")).toBe("write");
    expect(osc52Action("ask")).toBe("ask");
    expect(osc52Action("never")).toBe("ignore");
  });
});

describe("splitMouseModes", () => {
  it("separates mouse tracking modes from other DECSET modes", () => {
    expect(splitMouseModes([1000, 1006, 25])).toEqual({ mouse: [1000, 1006], other: [25] });
  });

  it("recognises every mouse mode", () => {
    const modes = [9, 1000, 1001, 1002, 1003, 1005, 1006, 1015, 1016];
    expect(splitMouseModes(modes)).toEqual({ mouse: modes, other: [] });
  });

  it("keeps non-mouse modes such as bracketed paste and alt screen", () => {
    expect(splitMouseModes([2004, 1049, 1])).toEqual({ mouse: [], other: [2004, 1049, 1] });
  });
});

describe("update copy", () => {
  it("formats the banner text", () => {
    expect(updateBannerText("0.2.0")).toBe("AtlasTerm 0.2.0 is available.");
  });

  it("formats the dialog text with a release date", () => {
    expect(
      updateDialogText({
        current: "0.1.0",
        version: "0.2.0",
        released: "2026-12-01",
        download_url: "https://github.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/a.exe",
      }),
    ).toEqual({
      title: "AtlasTerm 0.2.0 is available",
      body: "You have 0.1.0. Released 2026-12-01.",
    });
  });

  it("omits Released when released is null", () => {
    const text = updateDialogText({
      current: "0.1.0",
      version: "0.2.0",
      released: null,
      download_url: "https://github.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/a.exe",
    });
    expect(text.title).toBe("AtlasTerm 0.2.0 is available");
    expect(text.body.trim()).toBe("You have 0.1.0.");
    expect(text.body).not.toContain("Released");
  });

  // The spec fixes the manual-check copy but not the helper's name, so look for it
  // among the module's exports (string constants or functions of the result/current).
  function producesString(expected: string, args: unknown[][]): boolean {
    for (const value of Object.values(model)) {
      if (typeof value === "string" && value === expected) return true;
      if (typeof value === "function") {
        for (const a of args) {
          try {
            const out = (value as (...xs: unknown[]) => unknown)(...a);
            if (out === expected) return true;
          } catch {
            // not the helper we are looking for
          }
        }
      }
    }
    return false;
  }

  it("provides the manual up-to-date copy", () => {
    const expected = "AtlasTerm 0.1.0 is the newest version.";
    expect(
      producesString(expected, [
        [{ status: "upToDate", info: null, current: "0.1.0" }],
        ["0.1.0"],
      ]),
    ).toBe(true);
  });

  it("provides the manual failure copy", () => {
    const expected = "Could not check for updates. Check your internet connection and try again.";
    expect(
      producesString(expected, [[{ status: "failed", info: null, current: "0.1.0" }], []]),
    ).toBe(true);
  });
});
