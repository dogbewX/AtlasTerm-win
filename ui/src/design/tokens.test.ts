import { describe, expect, it } from "vitest";
import tokens from "./tokens.json";
import { ATLAS_DARK_THEME, ATLAS_LIGHT_THEME } from "../terminal/TerminalThemes";

function findColorToken(name: string): { dark: string; light: string } {
  const entry = tokens.color.tokens.find((t) => t.name === name);
  if (!entry || typeof entry.value === "string") {
    throw new Error(`Expected themed color token: ${name}`);
  }
  return entry.value;
}

describe("AtlasKit tokens.json parity", () => {
  it("keeps Atlas Dark and Atlas Light xterm themes aligned with AtlasKit tokens.json", () => {
    const surface = findColorToken("surface");
    const ink = findColorToken("ink");
    const selection = findColorToken("selection");

    expect(ATLAS_DARK_THEME.background?.toLowerCase()).toBe(surface.dark);
    expect(ATLAS_DARK_THEME.foreground?.toLowerCase()).toBe(ink.dark);
    expect(ATLAS_DARK_THEME.selectionBackground?.toLowerCase()).toBe(selection.dark);

    expect(ATLAS_LIGHT_THEME.background?.toLowerCase()).toBe(surface.light);
    expect(ATLAS_LIGHT_THEME.foreground?.toLowerCase()).toBe(ink.light);
    expect(ATLAS_LIGHT_THEME.selectionBackground?.toLowerCase()).toBe(selection.light);

    const ansiKeys = [
      "black",
      "red",
      "green",
      "yellow",
      "blue",
      "magenta",
      "cyan",
      "white",
      "brightBlack",
      "brightRed",
      "brightGreen",
      "brightYellow",
      "brightBlue",
      "brightMagenta",
      "brightCyan",
      "brightWhite",
    ] as const;

    ansiKeys.forEach((key, idx) => {
      const token = findColorToken(`ansi-${idx}`);
      expect(ATLAS_DARK_THEME[key]?.toLowerCase()).toBe(token.dark);
      expect(ATLAS_LIGHT_THEME[key]?.toLowerCase()).toBe(token.light);
    });
  });

  it("includes expected AtlasSuite shell layout metrics", () => {
    const layoutMap = new Map(tokens.layout.tokens.map((t) => [t.name, t.value]));
    expect(layoutMap.get("toolbar-height")).toBe("44px");
    expect(layoutMap.get("bar-height")).toBe("28px");
    expect(layoutMap.get("pane-header-height")).toBe("20px");
    expect(layoutMap.get("sidebar-width")).toBe("220px");
    expect(layoutMap.get("inspector-width")).toBe("300px");
    expect(layoutMap.get("sheet-width")).toBe("460px");
  });
});
