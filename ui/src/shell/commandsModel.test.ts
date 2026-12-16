import { describe, expect, it } from "vitest";
import type { SavedCommand } from "../store/sessionTypes";
import {
  UNDO_WINDOW_MS,
  countChipLabel,
  exitDotStatus,
  isCommandStarred,
  isSavedDeleteKey,
  isUndoShortcut,
  restoreInput,
  savedEntryToRemove,
} from "./commandsModel";

function saved(over: Partial<SavedCommand>): SavedCommand {
  return {
    id: "a",
    scope: "all",
    owner: null,
    name: "n",
    text: "ls",
    sort: 0,
    createdAt: 0,
    updatedAt: 0,
    sourceCommandId: null,
    ...over,
  };
}

describe("commandsModel", () => {
  it("countChipLabel", () => {
    expect(countChipLabel(1)).toBeNull();
    expect(countChipLabel(42)).toBe("×42");
  });

  it("exitDotStatus", () => {
    expect(exitDotStatus({ endedAt: null, exitCode: null })).toBe("working");
    expect(exitDotStatus({ endedAt: 1, exitCode: 0 })).toBe("done");
    expect(exitDotStatus({ endedAt: 1, exitCode: null })).toBe("done");
    expect(exitDotStatus({ endedAt: 1, exitCode: 2 })).toBe("blocked");
  });

  it("isCommandStarred by text and run id", () => {
    const list = [saved({ text: "git status", sourceCommandId: 7 })];
    expect(isCommandStarred(list, "  git status ", [])).toBe(true);
    expect(isCommandStarred(list, "other", [7])).toBe(true);
    expect(isCommandStarred(list, "other", [8])).toBe(false);
    expect(isCommandStarred([], "x", [])).toBe(false);
  });

  it("savedEntryToRemove picks session over section over all", () => {
    const all = saved({ id: "all", scope: "all", text: "x" });
    const sec = saved({ id: "sec", scope: "section", text: "x" });
    const ses = saved({ id: "ses", scope: "session", text: "x" });
    expect(savedEntryToRemove([all, sec, ses], "x", [])?.id).toBe("ses");
    expect(savedEntryToRemove([all, sec], "x", [])?.id).toBe("sec");
    expect(savedEntryToRemove([all], "x", [])?.id).toBe("all");
    expect(savedEntryToRemove([all], "y", [])).toBeUndefined();
  });

  it("restoreInput keeps identity fields", () => {
    const s = saved({
      id: "i",
      scope: "section",
      owner: "o",
      name: "nm",
      text: "t",
      sourceCommandId: 3,
    });
    expect(restoreInput(s)).toEqual({
      id: "i",
      scope: "section",
      owner: "o",
      name: "nm",
      text: "t",
      sourceCommandId: 3,
    });
  });

  it("isUndoShortcut", () => {
    const base = { key: "z", ctrlKey: true, shiftKey: false, altKey: false };
    expect(isUndoShortcut(base)).toBe(true);
    expect(isUndoShortcut({ ...base, shiftKey: true })).toBe(false);
    expect(isUndoShortcut({ ...base, altKey: true })).toBe(false);
    expect(isUndoShortcut({ ...base, ctrlKey: false })).toBe(false);
  });

  it("isSavedDeleteKey", () => {
    expect(isSavedDeleteKey("Backspace")).toBe(true);
    expect(isSavedDeleteKey("Delete")).toBe(true);
    expect(isSavedDeleteKey("Enter")).toBe(false);
  });

  it("UNDO_WINDOW_MS", () => {
    expect(UNDO_WINDOW_MS).toBe(10000);
  });
});
