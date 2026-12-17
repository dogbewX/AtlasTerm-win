import type { ShortcutAction } from "./keymap";

export interface ShortcutRow {
  action: string;
  keys: string;
  /** The `matchWindowsShortcut` action this row routes to; absent when TerminalManager handles it. */
  shortcut?: ShortcutAction["type"];
}

/**
 * Read-only shortcut table for Settings ▸ Shortcuts: one row per action row of
 * the docs/ARCHITECTURE.md §4.5 table, with the same Windows chords. Rows that
 * pair two actions carry the first action's route.
 */
export const SHORTCUTS: ShortcutRow[] = [
  { action: "New tab", keys: "Ctrl+Shift+T", shortcut: "newTab" },
  { action: "Close pane / Close tab", keys: "Ctrl+Shift+W / Ctrl+Alt+W", shortcut: "closePane" },
  { action: "Focus pane in direction", keys: "Alt+← ↑ → ↓", shortcut: "focusPaneDirection" },
  { action: "Next / previous tab", keys: "Ctrl+Tab / Ctrl+Shift+Tab · Alt+1…9", shortcut: "nextTab" },
  { action: "Next / previous section", keys: "Ctrl+Alt+↓ / Ctrl+Alt+↑", shortcut: "nextSection" },
  {
    action: "Layout: 2 / 2 stacked / 3 / 4",
    keys: "Ctrl+Alt+2 / Ctrl+Alt+Shift+2 / Ctrl+Alt+3 / Ctrl+Alt+4",
    shortcut: "setLayout",
  },
  { action: "Expand session", keys: "Ctrl+Shift+Enter", shortcut: "expandSession" },
  { action: "Rename tab", keys: "Ctrl+Shift+R", shortcut: "renameTab" },
  { action: "Jump to next blocked agent", keys: "Ctrl+Alt+B", shortcut: "focusNextBlocked" },
  { action: "Toggle sidebar / inspector", keys: "Ctrl+Alt+S / Ctrl+Alt+I", shortcut: "toggleSidebar" },
  { action: "Show commands (Inspector)", keys: "Ctrl+Alt+C", shortcut: "showCommands" },
  { action: "Save selection as command", keys: "Ctrl+Shift+S", shortcut: "saveSelectionAsCommand" },
  { action: "New section / Open folder", keys: "Ctrl+Shift+N / Ctrl+Shift+O", shortcut: "newSection" },
  { action: "New agent / New worktree", keys: "Ctrl+Alt+N / Ctrl+Alt+G", shortcut: "newAgent" },
  { action: "Sessions window", keys: "Ctrl+Alt+H", shortcut: "openSessionsWindow" },
  { action: "Settings", keys: "Ctrl+,", shortcut: "openSettings" },
  { action: "Copy / Paste / Paste selection", keys: "Ctrl+Shift+C / Ctrl+Shift+V / Alt+Shift+V" },
  { action: "Interrupt running process", keys: "Ctrl+Shift+." },
];
