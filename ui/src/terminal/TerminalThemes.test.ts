import { describe, expect, it } from "vitest";
import type { ITheme } from "@xterm/xterm";
import type { CustomTheme, TerminalTheme } from "../store/settingsTypes";
import {
  ATLAS_DARK_THEME,
  ATLAS_LIGHT_THEME,
  coreThemeToXterm,
  resolveTerminalThemeChoice,
} from "./TerminalThemes";

const ANSI_KEYS: Array<keyof ITheme> = [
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
];

function hex(r: number, g: number, b: number): string {
  return `#${[r, g, b].map((v) => v.toString(16).padStart(2, "0")).join("")}`;
}

function sampleTheme(name = "Solar Test"): TerminalTheme {
  return {
    name,
    variant: "dark",
    background: { r: 0x01, g: 0x02, b: 0x03 },
    foreground: { r: 0xaa, g: 0xbb, b: 0xcc },
    cursor: { r: 0xfe, g: 0xdc, b: 0xba },
    selection: { r: 0x12, g: 0x34, b: 0x56 },
    ansi: Array.from({ length: 16 }, (_, i) => ({ r: i * 10, g: 0x80, b: 255 - i })),
  };
}

function lower(value: string | undefined): string | undefined {
  return value?.toLowerCase();
}

describe("coreThemeToXterm", () => {
  it("maps the base colours", () => {
    const xt = coreThemeToXterm(sampleTheme());
    expect(lower(xt.background)).toBe("#010203");
    expect(lower(xt.foreground)).toBe("#aabbcc");
    expect(lower(xt.cursor)).toBe("#fedcba");
    expect(lower(xt.selectionBackground)).toBe("#123456");
  });

  it("maps all 16 ANSI colours in order", () => {
    const theme = sampleTheme();
    const xt = coreThemeToXterm(theme);
    ANSI_KEYS.forEach((key, i) => {
      const c = theme.ansi[i];
      expect(lower(xt[key] as string | undefined), `ansi ${i} -> ${String(key)}`).toBe(
        hex(c.r, c.g, c.b),
      );
    });
  });
});

describe("resolveTerminalThemeChoice", () => {
  const custom: CustomTheme[] = [{ id: "solar", theme: sampleTheme() }];

  it("match gives the variant default", () => {
    expect(resolveTerminalThemeChoice("match", "dark", custom)).toEqual(ATLAS_DARK_THEME);
    expect(resolveTerminalThemeChoice("match", "light", custom)).toEqual(ATLAS_LIGHT_THEME);
  });

  it("atlas-dark and atlas-light ignore the variant", () => {
    expect(resolveTerminalThemeChoice("atlas-dark", "light", custom)).toEqual(ATLAS_DARK_THEME);
    expect(resolveTerminalThemeChoice("atlas-light", "dark", custom)).toEqual(ATLAS_LIGHT_THEME);
  });

  it("a custom id gives that theme", () => {
    const resolved = resolveTerminalThemeChoice("solar", "light", custom);
    expect(resolved).toEqual(coreThemeToXterm(sampleTheme()));
    expect(lower(resolved.background)).toBe("#010203");
  });

  it("an unknown id falls back to the variant default", () => {
    expect(resolveTerminalThemeChoice("missing", "dark", custom)).toEqual(ATLAS_DARK_THEME);
    expect(resolveTerminalThemeChoice("missing", "light", [])).toEqual(ATLAS_LIGHT_THEME);
  });
});
