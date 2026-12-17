import { describe, expect, it } from "vitest";
import { matchWindowsShortcut } from "./keymap";

describe("Windows keymap", () => {
  it("never hijacks terminal Ctrl chords", () => {
    for (const key of ["c", "w", "r", "d", "z", "l", "a", "e"]) {
      expect(
        matchWindowsShortcut({
          key,
          ctrlKey: true,
          shiftKey: false,
          altKey: false,
        }),
      ).toBeNull();
    }
  });

  it("maps plain Ctrl+, to openSettings", () => {
    expect(
      matchWindowsShortcut({ key: ",", code: "Comma", ctrlKey: true, shiftKey: false, altKey: false }),
    ).toEqual({ type: "openSettings" });
    expect(
      matchWindowsShortcut({ key: ",", ctrlKey: true, shiftKey: false, altKey: false }),
    ).toEqual({ type: "openSettings" });
    // Non-US layouts may produce another key value on the Comma key.
    expect(
      matchWindowsShortcut({ key: ";", code: "Comma", ctrlKey: true, shiftKey: false, altKey: false }),
    ).toEqual({ type: "openSettings" });
  });

  it("does not map Ctrl+, with extra modifiers or without Ctrl", () => {
    expect(
      matchWindowsShortcut({ key: "<", code: "Comma", ctrlKey: true, shiftKey: true, altKey: false }),
    ).toBeNull();
    expect(
      matchWindowsShortcut({ key: ",", code: "Comma", ctrlKey: true, shiftKey: true, altKey: false }),
    ).toBeNull();
    expect(
      matchWindowsShortcut({ key: ",", code: "Comma", ctrlKey: true, shiftKey: false, altKey: true }),
    ).toBeNull();
    expect(
      matchWindowsShortcut({
        key: ",",
        code: "Comma",
        ctrlKey: true,
        shiftKey: false,
        altKey: false,
        metaKey: true,
      }),
    ).toBeNull();
    expect(
      matchWindowsShortcut({ key: ",", code: "Comma", ctrlKey: false, shiftKey: false, altKey: false }),
    ).toBeNull();
  });

  it("maps Ctrl+Shift, Ctrl+Alt, and Alt navigation chords", () => {
    expect(
      matchWindowsShortcut({
        key: "T",
        ctrlKey: true,
        shiftKey: true,
        altKey: false,
      }),
    ).toEqual({ type: "newTab" });

    expect(
      matchWindowsShortcut({
        key: "2",
        code: "Digit2",
        ctrlKey: true,
        shiftKey: false,
        altKey: true,
      }),
    ).toEqual({ type: "setLayout", shape: 2, orientation: "horizontal" });

    expect(
      matchWindowsShortcut({
        key: "@",
        code: "Digit2",
        ctrlKey: true,
        shiftKey: true,
        altKey: true,
      }),
    ).toEqual({ type: "setLayout", shape: 2, orientation: "vertical" });

    expect(
      matchWindowsShortcut({
        key: "ArrowRight",
        ctrlKey: false,
        shiftKey: false,
        altKey: true,
      }),
    ).toEqual({ type: "focusPaneDirection", direction: "right" });

    expect(
      matchWindowsShortcut({
        key: "Tab",
        ctrlKey: true,
        shiftKey: true,
        altKey: false,
      }),
    ).toEqual({ type: "prevTab" });

    expect(
      matchWindowsShortcut({
        key: "3",
        ctrlKey: false,
        shiftKey: false,
        altKey: true,
      }),
    ).toEqual({ type: "selectTabIndex", index: 2 });

    expect(
      matchWindowsShortcut({
        key: "b",
        ctrlKey: true,
        shiftKey: false,
        altKey: true,
      }),
    ).toEqual({ type: "focusNextBlocked" });

    expect(
      matchWindowsShortcut({
        key: "n",
        ctrlKey: true,
        shiftKey: false,
        altKey: true,
      }),
    ).toEqual({ type: "newAgent" });

    expect(
      matchWindowsShortcut({
        key: "c",
        ctrlKey: true,
        shiftKey: false,
        altKey: true,
      }),
    ).toEqual({ type: "showCommands" });

    expect(
      matchWindowsShortcut({
        key: "S",
        ctrlKey: true,
        shiftKey: true,
        altKey: false,
      }),
    ).toEqual({ type: "saveSelectionAsCommand" });

    expect(
      matchWindowsShortcut({
        key: "h",
        ctrlKey: true,
        shiftKey: false,
        altKey: true,
      }),
    ).toEqual({ type: "openSessionsWindow" });
  });

  it("maps Ctrl+Alt+G to newWorktree only without Shift", () => {
    expect(
      matchWindowsShortcut({ key: "g", ctrlKey: true, altKey: true, shiftKey: false }),
    ).toEqual({ type: "newWorktree" });
    expect(
      matchWindowsShortcut({ key: "g", ctrlKey: true, altKey: false, shiftKey: false }),
    ).toBeNull();
    expect(
      matchWindowsShortcut({ key: "G", ctrlKey: true, altKey: false, shiftKey: true }),
    ).toBeNull();
    expect(
      matchWindowsShortcut({ key: "G", ctrlKey: true, altKey: true, shiftKey: true }),
    ).toBeNull();
  });
});
