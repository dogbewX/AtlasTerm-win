import { describe, expect, it } from "vitest";
import type { GitStatus, Session, Workspace } from "../store/sessionTypes";
import {
  formatAheadBehind,
  formatDirty,
  repoSectionsForPicker,
  suggestBranchName,
} from "./worktreeModel";

function section(id: string, repoRoot: string | null, isWorktree = false): Workspace {
  return {
    id,
    name: id,
    root: repoRoot ?? "C:\\tmp",
    repoRoot,
    isWorktree,
    branch: null,
    tabs: [],
    selectedTabId: null,
    collapsedInSidebar: false,
    pinned: false,
  };
}

function session(workspaces: Workspace[]): Session {
  return {
    v: 1,
    workspaces,
    focusedWorkspaceId: null,
    sidebarVisible: true,
    inspectorVisible: false,
    defaultFolder: null,
  };
}

function status(partial: Partial<GitStatus>): GitStatus {
  return { branch: "main", upstream: true, ahead: 0, behind: 0, dirtyCount: 0, ...partial };
}

describe("suggestBranchName", () => {
  const date = new Date(2026, 11, 16, 9, 18);

  it("uses the agent kind and a local timestamp", () => {
    expect(suggestBranchName("claude", date)).toBe("agent/claude-20261216-0918");
  });

  it("falls back to shell without an agent", () => {
    expect(suggestBranchName(null, date)).toBe("agent/shell-20261216-0918");
  });
});

describe("repoSectionsForPicker", () => {
  it("returns nothing without a session", () => {
    expect(repoSectionsForPicker(null)).toEqual([]);
  });

  it("drops sections without a repo root", () => {
    const result = repoSectionsForPicker(session([section("a", null), section("b", "C:\\repo")]));
    expect(result.map((s) => s.id)).toEqual(["b"]);
  });

  it("dedupes by repo root case-insensitively and across separators", () => {
    const result = repoSectionsForPicker(
      session([
        section("a", "C:\\Code\\Repo"),
        section("b", "c:/code/repo"),
        section("c", "C:\\Other"),
      ]),
    );
    expect(result.map((s) => s.id)).toEqual(["a", "c"]);
  });

  it("prefers the non-worktree section even when the worktree comes first", () => {
    const result = repoSectionsForPicker(
      session([section("wt", "C:/Code/Repo", true), section("main", "C:\\code\\repo", false)]),
    );
    expect(result.map((s) => s.id)).toEqual(["main"]);
  });
});

describe("formatAheadBehind", () => {
  it("formats ahead / behind", () => {
    expect(formatAheadBehind(status({ ahead: 2, behind: 0 }))).toBe("2 / 0");
  });

  it("reports a missing upstream", () => {
    expect(formatAheadBehind(status({ upstream: false, ahead: 2 }))).toBe("No upstream");
  });
});

describe("formatDirty", () => {
  it("formats clean and dirty counts", () => {
    expect(formatDirty(0)).toBe("Clean");
    expect(formatDirty(3)).toBe("3 changed");
  });
});
