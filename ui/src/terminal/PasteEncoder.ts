/**
 * Pure paste normalization and multiline confirmation helpers (Spec 25).
 */

export function normalizeLineEndings(text: string): string {
  return text.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
}

export function isMultilinePaste(text: string): boolean {
  const normalized = normalizeLineEndings(text);
  // A single trailing newline on one line isn't multiline unless there are 2+ lines or internal newlines.
  return normalized.includes("\n");
}

export function countPasteLines(text: string): number {
  const normalized = normalizeLineEndings(text);
  if (!normalized) {
    return 0;
  }
  const trimmedTrailing = normalized.endsWith("\n")
    ? normalized.slice(0, -1)
    : normalized;
  return trimmedTrailing.split("\n").length;
}

export function flattenPasteToOneLine(text: string): string {
  return normalizeLineEndings(text)
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0)
    .join(" ");
}
