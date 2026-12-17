// @vitest-environment jsdom
/**
 * Interaction tests for the New/Remove Worktree modals (#033 follow-up).
 *
 * Lives beside `worktreeViews.test.tsx` because that file's static-render
 * tests replace `window` with a stub, which cannot share a jsdom environment.
 * Effects run here, so the preview fetch, status load and busy states are
 * exercised against a mocked `sessionClient` and stubbed store actions.
 */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentManifest, GitStatus, Session, SplitNode, Workspace } from "../../store/sessionTypes";

// TerminalManager / PtyClient pull in xterm addons that need browser globals.
vi.mock("../../terminal/TerminalManager", () => ({
  terminalManager: new Proxy({}, { get: () => () => undefined }),
}));
vi.mock("../../terminal/PtyClient", () => ({
  tauriPtyTransport: new Proxy({}, { get: () => () => Promise.resolve() }),
}));

const client = vi.hoisted(() => ({
  worktreeBootstrapPreview: vi.fn(),
  worktreeStatus: vi.fn(),
}));

vi.mock("../../store/SessionClient", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../store/SessionClient")>();
  return { ...actual, sessionClient: { ...actual.sessionClient, ...client } };
});

import { useSessionStore } from "../../store/sessionStore";
import { NewWorktreeModal } from "../NewWorktreeModal";
import { RemoveWorktreeModal } from "../RemoveWorktreeModal";

const MAIN_ROOT = "C:\\src\\atlas repo";
const WT_ROOT = "C:\\Users\\User\\.atlasterm\\worktrees\\atlas repo\\agent-claude-20261216-0918";
const WT_BRANCH = "agent/claude-20261216-0918";

function paneNode(id: string, cwd: string): SplitNode {
  return {
    type: "pane",
    pane: {
      id,
      cwd,
      title: "pwsh",
      customTitle: null,
      shell: "pwsh.exe",
      shellArgs: [],
      shellLabel: "PowerShell 7",
      agent: null,
    },
  };
}

function section(id: string, name: string, root: string, extra: Partial<Workspace> = {}): Workspace {
  return {
    id,
    name,
    root,
    repoRoot: null,
    isWorktree: false,
    branch: null,
    tabs: [
      {
        id: `${id}-tab`,
        title: null,
        layout: paneNode(`${id}-pane`, root),
        focusedPaneId: `${id}-pane`,
        zoomedPaneId: null,
        isGrid: false,
        gridShape: null,
        gridOrientation: "columns" as Workspace["tabs"][number]["gridOrientation"],
      },
    ],
    selectedTabId: `${id}-tab`,
    collapsedInSidebar: false,
    pinned: false,
    ...extra,
  };
}

const MAIN = section("sec-main", "atlas repo", MAIN_ROOT, { repoRoot: MAIN_ROOT, branch: "main" });
const WORKTREE = section("sec-wt", WT_BRANCH, WT_ROOT, {
  repoRoot: MAIN_ROOT,
  isWorktree: true,
  branch: WT_BRANCH,
});

const SESSION = {
  v: 2,
  workspaces: [MAIN, WORKTREE],
  focusedWorkspaceId: MAIN.id,
  sidebarVisible: true,
  inspectorVisible: true,
  defaultFolder: "C:\\Users\\User",
} as Session;

const MANIFESTS: AgentManifest[] = [
  { id: "zeta", displayName: "Zeta Agent", processNames: ["zeta"], launchCommand: ["zeta"] },
  { id: "codex", displayName: "Codex", processNames: ["codex"], launchCommand: ["codex"] },
  { id: "claude", displayName: "Claude Code", processNames: ["claude"], launchCommand: ["claude"] },
];

const initialState = useSessionStore.getState();
const createWorktree = vi.fn();
const removeWorktree = vi.fn();

function seed(extra: Partial<ReturnType<typeof useSessionStore.getState>>): void {
  useSessionStore.setState({
    session: SESSION,
    manifests: MANIFESTS,
    createWorktree,
    removeWorktree,
    ...extra,
  });
}

function button(name: string): HTMLButtonElement {
  return screen.getByRole("button", { name }) as HTMLButtonElement;
}

beforeEach(() => {
  client.worktreeBootstrapPreview.mockReset();
  client.worktreeStatus.mockReset();
  createWorktree.mockReset();
  removeWorktree.mockReset();
});

afterEach(() => {
  cleanup();
  useSessionStore.setState(initialState, true);
});

describe("NewWorktreeModal interactions", () => {
  it("A: sends bootstrap: null when submitted before the preview resolves", () => {
    client.worktreeBootstrapPreview.mockReturnValue(new Promise(() => {}));
    createWorktree.mockResolvedValue({});
    seed({ newWorktreeModal: {} });
    render(createElement(NewWorktreeModal));

    fireEvent.click(button("Create"));

    expect(createWorktree).toHaveBeenCalledTimes(1);
    expect(createWorktree).toHaveBeenCalledWith(
      expect.objectContaining({ repo: MAIN_ROOT, agent: "claude", bootstrap: null }),
    );
  });

  it("C: the branch follows the agent until it is edited", () => {
    client.worktreeBootstrapPreview.mockReturnValue(new Promise(() => {}));
    seed({ newWorktreeModal: {} });
    render(createElement(NewWorktreeModal));

    const branch = screen.getByLabelText("Branch") as HTMLInputElement;
    const agent = screen.getByLabelText("Launch agent") as HTMLSelectElement;
    expect(branch.value.startsWith("agent/claude-")).toBe(true);

    fireEvent.change(agent, { target: { value: "codex" } });
    expect(branch.value.startsWith("agent/codex-")).toBe(true);

    fireEvent.change(branch, { target: { value: "feature/mine" } });
    fireEvent.change(agent, { target: { value: "zeta" } });
    expect(branch.value).toBe("feature/mine");
  });

  it("D: shows a disabled Creating… button while createWorktree is pending", () => {
    client.worktreeBootstrapPreview.mockReturnValue(new Promise(() => {}));
    createWorktree.mockReturnValue(new Promise(() => {}));
    seed({ newWorktreeModal: {} });
    render(createElement(NewWorktreeModal));

    fireEvent.click(button("Create"));

    const creating = button("Creating…");
    expect(creating.disabled).toBe(true);
    expect(screen.queryByRole("button", { name: "Create" })).toBeNull();
  });
});

describe("RemoveWorktreeModal interactions", () => {
  it("B: keeps Remove disabled for a dirty worktree until Force is checked", async () => {
    const status: GitStatus = { branch: WT_BRANCH, upstream: false, ahead: 0, behind: 0, dirtyCount: 2 };
    client.worktreeStatus.mockResolvedValue(status);
    removeWorktree.mockReturnValue(new Promise(() => {}));
    seed({ removeWorktreeSectionId: WORKTREE.id });
    render(createElement(RemoveWorktreeModal));

    await screen.findByText("2 changed");
    expect(client.worktreeStatus).toHaveBeenCalledWith(WT_ROOT);
    expect(button("Remove").disabled).toBe(true);

    fireEvent.click(screen.getByLabelText("Force (discard uncommitted changes)"));
    expect(button("Remove").disabled).toBe(false);

    fireEvent.click(button("Remove"));
    expect(removeWorktree).toHaveBeenCalledTimes(1);
    expect(removeWorktree).toHaveBeenCalledWith({ sectionId: WORKTREE.id, force: true });
  });
});
