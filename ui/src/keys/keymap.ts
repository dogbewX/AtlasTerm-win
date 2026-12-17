import type { Direction, GridOrientation } from "../store/sessionTypes";

export type ShortcutAction =
  | { type: "newTab" }
  | { type: "closePane" }
  | { type: "closeTab" }
  | { type: "focusPaneDirection"; direction: Direction }
  | { type: "nextTab" }
  | { type: "prevTab" }
  | { type: "selectTabIndex"; index: number }
  | { type: "nextSection" }
  | { type: "prevSection" }
  | { type: "setLayout"; shape: 2 | 3 | 4; orientation: GridOrientation }
  | { type: "expandSession" }
  | { type: "renameTab" }
  | { type: "toggleSidebar" }
  | { type: "toggleInspector" }
  | { type: "showCommands" }
  | { type: "saveSelectionAsCommand" }
  | { type: "openSessionsWindow" }
  | { type: "newSection" }
  | { type: "newAgent" }
  | { type: "newWorktree" }
  | { type: "focusNextBlocked" }
  | { type: "interrupt" }
  | { type: "openSettings" };

export interface KeyEventLike {
  key: string;
  code?: string;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  metaKey?: boolean;
}

/**
 * Pure Windows shortcut router matching docs/ARCHITECTURE.md section 4.5.
 * Never hijacks terminal Ctrl chords (Ctrl+C, Ctrl+W, Ctrl+R, Ctrl+D, Ctrl+Z, etc.).
 */
export function matchWindowsShortcut(event: KeyEventLike): ShortcutAction | null {
  if (event.metaKey) {
    return null;
  }

  const key = event.key.toLowerCase();

  // Ctrl+Tab / Ctrl+Shift+Tab -> Next / previous tab
  if (event.ctrlKey && !event.altKey && event.key === "Tab") {
    return event.shiftKey ? { type: "prevTab" } : { type: "nextTab" };
  }

  // Ctrl+Alt chords
  if (event.ctrlKey && event.altKey) {
    if (!event.shiftKey) {
      if (key === "w") return { type: "closeTab" };
      if (event.key === "ArrowDown") return { type: "nextSection" };
      if (event.key === "ArrowUp") return { type: "prevSection" };
      if (key === "2" || event.code === "Digit2") {
        return { type: "setLayout", shape: 2, orientation: "horizontal" };
      }
      if (key === "3" || event.code === "Digit3") {
        return { type: "setLayout", shape: 3, orientation: "horizontal" };
      }
      if (key === "4" || event.code === "Digit4") {
        return { type: "setLayout", shape: 4, orientation: "horizontal" };
      }
      if (key === "s") return { type: "toggleSidebar" };
      if (key === "i") return { type: "toggleInspector" };
      if (key === "c") return { type: "showCommands" };
      if (key === "h") return { type: "openSessionsWindow" };
      if (key === "b") return { type: "focusNextBlocked" };
      if (key === "n") return { type: "newAgent" };
      if (key === "g") return { type: "newWorktree" };
    } else if (key === "2" || key === "@" || event.code === "Digit2") {
      return { type: "setLayout", shape: 2, orientation: "vertical" };
    }
    return null;
  }

  // Ctrl+, -> Settings (plain Ctrl, no Shift/Alt; not a terminal control chord)
  if (
    event.ctrlKey &&
    !event.shiftKey &&
    !event.altKey &&
    (event.key === "," || event.code === "Comma")
  ) {
    return { type: "openSettings" };
  }

  // Ctrl+Shift chords (never plain Ctrl!)
  if (event.ctrlKey && event.shiftKey && !event.altKey) {
    if (key === "t") return { type: "newTab" };
    if (key === "w") return { type: "closePane" };
    if (key === "enter") return { type: "expandSession" };
    if (key === "r") return { type: "renameTab" };
    if (key === "s") return { type: "saveSelectionAsCommand" };
    if (key === "n") return { type: "newSection" };
    if (event.key === "." || event.code === "Period") return { type: "interrupt" };
    return null;
  }

  // Alt chords (without Ctrl/Shift)
  if (event.altKey && !event.ctrlKey && !event.shiftKey) {
    if (event.key === "ArrowLeft") {
      return { type: "focusPaneDirection", direction: "left" };
    }
    if (event.key === "ArrowRight") {
      return { type: "focusPaneDirection", direction: "right" };
    }
    if (event.key === "ArrowUp") {
      return { type: "focusPaneDirection", direction: "up" };
    }
    if (event.key === "ArrowDown") {
      return { type: "focusPaneDirection", direction: "down" };
    }
    if (event.key >= "1" && event.key <= "9") {
      return { type: "selectTabIndex", index: Number(event.key) - 1 };
    }
  }

  return null;
}
