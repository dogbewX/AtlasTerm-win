// Pure helpers for the Inspector Commands tab (no React/DOM imports).
import type {
  SaveCommandInput,
  SavedCommand,
  ShellCommandRecord,
} from "../store/sessionTypes";

export const UNDO_WINDOW_MS = 10_000;

export type ExitDotStatus = "working" | "done" | "blocked";

export function exitDotStatus(
  record: Pick<ShellCommandRecord, "endedAt" | "exitCode">,
): ExitDotStatus {
  if (record.endedAt === null) return "working";
  if (record.exitCode === null || record.exitCode === 0) return "done";
  return "blocked";
}

export function countChipLabel(count: number): string | null {
  return count > 1 ? `\u00d7${count}` : null;
}

function matchesRow(
  entry: SavedCommand,
  trimmed: string,
  runIds: readonly number[],
): boolean {
  if (trimmed && entry.text.trim() === trimmed) return true;
  return entry.sourceCommandId !== null && runIds.includes(entry.sourceCommandId);
}

export function isCommandStarred(
  savedList: readonly SavedCommand[],
  command: string,
  runIds: readonly number[],
): boolean {
  const trimmed = command.trim();
  return savedList.some((e) => matchesRow(e, trimmed, runIds));
}

const SCOPE_RANK: Record<SavedCommand["scope"], number> = {
  session: 0,
  section: 1,
  all: 2,
};

/** Narrowest scope first: session, then section, then all. */
export function savedEntryToRemove(
  savedList: readonly SavedCommand[],
  command: string,
  runIds: readonly number[],
): SavedCommand | undefined {
  const trimmed = command.trim();
  let best: SavedCommand | undefined;
  for (const e of savedList) {
    if (!matchesRow(e, trimmed, runIds)) continue;
    if (!best || SCOPE_RANK[e.scope] < SCOPE_RANK[best.scope]) best = e;
  }
  return best;
}

export function restoreInput(saved: SavedCommand): SaveCommandInput {
  return {
    id: saved.id,
    scope: saved.scope,
    owner: saved.owner,
    name: saved.name,
    text: saved.text,
    sourceCommandId: saved.sourceCommandId,
  };
}

export function isUndoShortcut(e: {
  key: string;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
}): boolean {
  return e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "z";
}

export function isSavedDeleteKey(key: string): boolean {
  return key === "Backspace" || key === "Delete";
}
