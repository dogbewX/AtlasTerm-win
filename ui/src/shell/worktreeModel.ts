import type { BootstrapPreview, GitStatus, Session, Workspace } from "../store/sessionTypes";

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

/** `agent/<kind>-<yyyymmdd-hhmm>` in local time; `shell` when no agent is chosen. */
export function suggestBranchName(kind: string | null, date: Date = new Date()): string {
  const slug = kind?.trim() || "shell";
  const stamp =
    `${date.getFullYear()}${pad2(date.getMonth() + 1)}${pad2(date.getDate())}` +
    `-${pad2(date.getHours())}${pad2(date.getMinutes())}`;
  return `agent/${slug}-${stamp}`;
}

/** Case-insensitive, separator-agnostic key for comparing Windows paths. */
export function repoKey(path: string): string {
  return path.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
}

/**
 * Open sections with a repo root, one per repository (case-insensitive), preferring the
 * main checkout over a worktree section. Keeps first-seen order.
 */
export function repoSectionsForPicker(session: Session | null): Workspace[] {
  if (!session) return [];
  const order: string[] = [];
  const byRepo = new Map<string, Workspace>();
  for (const section of session.workspaces) {
    if (!section.repoRoot) continue;
    const key = repoKey(section.repoRoot);
    const existing = byRepo.get(key);
    if (!existing) {
      order.push(key);
      byRepo.set(key, section);
    } else if (existing.isWorktree && !section.isWorktree) {
      byRepo.set(key, section);
    }
  }
  return order.map((key) => byRepo.get(key)!);
}

/** `"2 / 0"` (ahead / behind), or `No upstream`. */
export function formatAheadBehind(status: GitStatus): string {
  if (!status.upstream) return "No upstream";
  return `${status.ahead} / ${status.behind}`;
}

/** `Clean` or `N changed`. */
export function formatDirty(n: number): string {
  return n > 0 ? `${n} changed` : "Clean";
}

/**
 * The `bootstrap` flag sent with `worktree_create`. While the preview is
 * unknown (still loading or failed) this is `null` so the backend applies its
 * own default (bootstrap when a config exists); otherwise it reflects the
 * checkbox, which is forced off when no config was found.
 */
export function bootstrapRequestFlag(
  preview: BootstrapPreview | null,
  checked: boolean,
): boolean | null {
  if (!preview) return null;
  return Boolean(preview.config) && checked;
}
