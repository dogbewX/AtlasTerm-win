import type { ITheme } from "@xterm/xterm";

export type ThemeMode = "dark" | "light";

/** Atlas Dark terminal palette — matches crates/atlasterm-core/src/theme/mod.rs. */
export const ATLAS_DARK_THEME: ITheme = {
  background: "#0D1117",
  foreground: "#E6EDF3",
  cursor: "#E6EDF3",
  cursorAccent: "#0D1117",
  selectionBackground: "#264F78",
  black: "#656C76",
  red: "#FF7B72",
  green: "#3FB950",
  yellow: "#D29922",
  blue: "#58A6FF",
  magenta: "#BC8CFF",
  cyan: "#39C5CF",
  white: "#B1BAC4",
  brightBlack: "#6E7681",
  brightRed: "#FFA198",
  brightGreen: "#56D364",
  brightYellow: "#E3B341",
  brightBlue: "#79C0FF",
  brightMagenta: "#D2A8FF",
  brightCyan: "#56D4DD",
  brightWhite: "#F0F6FC",
};

/** Atlas Light terminal palette — matches crates/atlasterm-core/src/theme/mod.rs. */
export const ATLAS_LIGHT_THEME: ITheme = {
  background: "#FFFFFF",
  foreground: "#1F2328",
  cursor: "#1F2328",
  cursorAccent: "#FFFFFF",
  selectionBackground: "#ADD6FF",
  black: "#24292F",
  red: "#CF222E",
  green: "#116329",
  yellow: "#4D2D00",
  blue: "#0969DA",
  magenta: "#8250DF",
  cyan: "#1B7C83",
  white: "#6E7781",
  brightBlack: "#57606A",
  brightRed: "#A40E26",
  brightGreen: "#1A7F37",
  brightYellow: "#633C01",
  brightBlue: "#218BFF",
  brightMagenta: "#A475F9",
  brightCyan: "#3192AA",
  brightWhite: "#8C959F",
};

export function resolveTerminalTheme(mode: ThemeMode): ITheme {
  return mode === "light" ? ATLAS_LIGHT_THEME : ATLAS_DARK_THEME;
}
