import type { ShortcutAction } from "./keymap";

export interface ShortcutRow {
  action: string;
  keys: string;
  /** The `matchWindowsShortcut` action this chord routes to; absent when TerminalManager handles it. */
  shortcut?: ShortcutAction["type"];
}

/**
 * Read-only shortcut table for Settings ▸ Shortcuts, following docs/ARCHITECTURE.md §4.5.
 * Rows that pair two actions in the doc table are split so each row has one chord.
 */
export const SHORTCUTS: ShortcutRow[] = [
  { action: "New tab", keys: "Ctrl+Shift+T", shortcut: "newTab" },
  { action: "Close pane", keys: "Ctrl+Shift+W", shortcut: "closePane" },
  { action: "Close tab", keys: "Ctrl+Alt+W", shortcut: "closeTab" },
  { action: "Focus pane left", keys: "Alt+←", shortcut: "focusPaneDirection" },
  { action: "Focus pane up", keys: "Alt+↑", shortcut: "focusPaneDirection" },
  { action: "Focus pane right", keys: "Alt+→", shortcut: "focusPaneDirection" },
  { action: "Focus pane down", keys: "Alt+↓", shortcut: "focusPaneDirection" },
  { action: "Next tab", keys: "Ctrl+Tab", shortcut: "nextTab" },
  { action: "Previous tab", keys: "Ctrl+Shift+Tab", shortcut: "prevTab" },
  { action: "Select tab 1…9", keys: "Alt+1…9", shortcut: "selectTabIndex" },
  { action: "Next section", keys: "Ctrl+Alt+↓", shortcut: "nextSection" },
  { action: "Previous section", keys: "Ctrl+Alt+↑", shortcut: "prevSection" },
  { action: "Layout: 2", keys: "Ctrl+Alt+2", shortcut: "setLayout" },
  { action: "Layout: 2 stacked", keys: "Ctrl+Alt+Shift+2", shortcut: "setLayout" },
  { action: "Layout: 3", keys: "Ctrl+Alt+3", shortcut: "setLayout" },
  { action: "Layout: 4", keys: "Ctrl+Alt+4", shortcut: "setLayout" },
  { action: "Expand session", keys: "Ctrl+Shift+Enter", shortcut: "expandSession" },
  { action: "Rename tab", keys: "Ctrl+Shift+R", shortcut: "renameTab" },
  { action: "Jump to next blocked agent", keys: "Ctrl+Alt+B", shortcut: "focusNextBlocked" },
  { action: "Toggle sidebar", keys: "Ctrl+Alt+S", shortcut: "toggleSidebar" },
  { action: "Toggle inspector", keys: "Ctrl+Alt+I", shortcut: "toggleInspector" },
  { action: "Show commands (Inspector)", keys: "Ctrl+Alt+C", shortcut: "showCommands" },
  { action: "Save selection as command", keys: "Ctrl+Shift+S", shortcut: "saveSelectionAsCommand" },
  { action: "New section", keys: "Ctrl+Shift+N", shortcut: "newSection" },
  { action: "Open folder", keys: "Ctrl+Shift+O" },
  { action: "New agent", keys: "Ctrl+Alt+N", shortcut: "newAgent" },
  { action: "New worktree", keys: "Ctrl+Alt+G" },
  { action: "Sessions window", keys: "Ctrl+Alt+H", shortcut: "openSessionsWindow" },
  { action: "Settings", keys: "Ctrl+,", shortcut: "openSettings" },
  { action: "Copy", keys: "Ctrl+Shift+C" },
  { action: "Paste", keys: "Ctrl+Shift+V" },
  { action: "Paste selection", keys: "Alt+Shift+V" },
  { action: "Interrupt running process", keys: "Ctrl+Shift+." },
];
