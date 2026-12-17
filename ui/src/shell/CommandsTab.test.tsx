// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../store/SessionClient", () => ({
  sessionClient: {
    getPaneCommands: vi.fn(),
    rankedCommands: vi.fn(),
    listSavedCommands: vi.fn(),
    deleteSavedCommand: vi.fn(),
    deleteSavedCommandBySource: vi.fn(),
    saveCommand: vi.fn(),
    reorderSavedCommands: vi.fn(),
    runSavedCommand: vi.fn(),
    moveSavedCommand: vi.fn(),
  },
}));

vi.mock("../terminal/TerminalManager", () => ({
  terminalManager: {
    getThemeMode: () => "dark",
    focus: vi.fn(),
  },
}));

vi.mock("../terminal/PtyClient", () => ({
  tauriPtyTransport: new Proxy({}, { get: () => () => Promise.resolve() }),
}));

import { sessionClient } from "../store/SessionClient";
import { useSessionStore } from "../store/sessionStore";
import type {
  Pane,
  RankedCommand,
  SavedCommand,
  ShellCommandRecord,
} from "../store/sessionTypes";
import { CommandsTab } from "./CommandsTab";
import { UNDO_WINDOW_MS, restoreInput } from "./commandsModel";

const client = vi.mocked(sessionClient);

const pane: Pane = {
  id: "p1",
  cwd: "C:\\work",
  title: "",
  customTitle: null,
  shell: null,
  shellArgs: [],
  shellLabel: "PowerShell",
  agent: null,
};

function record(id: number, command: string): ShellCommandRecord {
  return {
    id,
    sessionId: "sess1",
    seq: id,
    startedAt: 1000,
    endedAt: 2000,
    cwd: "C:\\work",
    command,
    exitCode: 0,
    output: null,
    outputBytes: 0,
    truncated: false,
  };
}

function saved(
  id: string,
  name: string,
  text: string,
  scope: SavedCommand["scope"],
  sort: number,
): SavedCommand {
  return {
    id,
    scope,
    owner: scope === "session" ? "sess1" : null,
    name,
    text,
    sort,
    createdAt: 1,
    updatedAt: 1,
    sourceCommandId: null,
  };
}

// Listed widest-first for "npm test" so the narrowest-scope pick is not just list order.
const SAVED: SavedCommand[] = [
  saved("s1", "build", "npm run build", "all", 0),
  saved("s3", "test-all", "npm test", "all", 1),
  saved("s2", "test-session", "npm test", "session", 2),
];

const RANKED: RankedCommand[] = [
  { command: "cargo test", count: 3, lastRun: record(201, "cargo test") },
  { command: "ls", count: 1, lastRun: record(202, "ls") },
  { command: "npm test", count: 2, lastRun: record(203, "npm test") },
];

async function flush() {
  for (let i = 0; i < 5; i += 1) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

async function renderTab() {
  const utils = render(<CommandsTab pane={pane} section={null} />);
  await flush();
  return utils;
}

function historyRow(container: HTMLElement, command: string): HTMLElement {
  const rows = Array.from(
    container.querySelectorAll<HTMLElement>(".atlas-history-item .atlas-cmd-row"),
  );
  const row = rows.find((r) => r.querySelector("bdi")?.textContent === command);
  if (!row) throw new Error(`no history row for ${command}`);
  return row;
}

function savedRow(name: string): HTMLElement {
  const row = screen.getByText(name).closest<HTMLElement>(".atlas-saved-row");
  if (!row) throw new Error(`no saved row for ${name}`);
  return row;
}

async function deleteBuild() {
  fireEvent.click(screen.getByRole("button", { name: "Remove build from Saved" }));
  await flush();
}

beforeEach(() => {
  vi.clearAllMocks();
  window.localStorage.clear();
  client.getPaneCommands.mockResolvedValue({
    sessionId: "sess1",
    loggingDisabled: false,
    commands: [],
    recentUnique: [record(100, "git status")],
    savedSourceIds: [],
  });
  client.rankedCommands.mockResolvedValue(RANKED);
  client.listSavedCommands.mockResolvedValue(SAVED);
  client.deleteSavedCommand.mockResolvedValue(true);
  client.saveCommand.mockResolvedValue(SAVED[0]);
  client.reorderSavedCommands.mockResolvedValue(undefined);
  useSessionStore.setState({
    registryVersion: 0,
    savedEditorDraft: null,
    clearSavedEditorDraft: vi.fn(),
    showPaneStatusToast: vi.fn(),
    runSavedCommandInNewTab: vi.fn(),
    openSessionsWindow: vi.fn(),
  });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("CommandsTab", () => {
  it("renders SAVED, RECENT IN THIS SESSION, HISTORY in order", async () => {
    const { container } = await renderTab();
    const labels = container.querySelectorAll<HTMLElement>(".atlas-section-label");
    const titles = Array.from(labels).map((el) => el.textContent);
    expect(titles).toEqual(["SAVED", "RECENT IN THIS SESSION", "HISTORY"]);
  });

  it("shows the count chip only when a ranked command ran more than once", async () => {
    const { container } = await renderTab();
    expect(
      historyRow(container, "cargo test").querySelector(".atlas-cmd-count")?.textContent,
    ).toBe("\u00d73");
    expect(
      historyRow(container, "npm test").querySelector(".atlas-cmd-count")?.textContent,
    ).toBe("\u00d72");
    expect(historyRow(container, "ls").querySelector(".atlas-cmd-count")).toBeNull();
  });

  it("passes the History filter text to rankedCommands as matching", async () => {
    await renderTab();
    expect(client.rankedCommands).toHaveBeenCalledWith({ limit: 10, matching: undefined });
    fireEvent.change(screen.getByPlaceholderText("Filter command or output…"), {
      target: { value: "cargo" },
    });
    await flush();
    expect(client.rankedCommands).toHaveBeenLastCalledWith({ limit: 10, matching: "cargo" });
  });

  it("deletes via the star button and shows the undo bar", async () => {
    await renderTab();
    expect(screen.queryByRole("status")).toBeNull();
    await deleteBuild();
    expect(client.deleteSavedCommand).toHaveBeenCalledWith("s1");
    const bar = screen.getByRole("status");
    expect(bar.textContent).toContain("Deleted build");
    expect(within(bar).getByRole("button", { name: "Undo" })).toBeTruthy();
  });

  it("Undo restores via saveCommand then reorderSavedCommands with the pre-delete order", async () => {
    await renderTab();
    await deleteBuild();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await flush();
    expect(client.saveCommand).toHaveBeenCalledTimes(1);
    expect(client.saveCommand).toHaveBeenCalledWith(restoreInput(SAVED[0]));
    expect(client.reorderSavedCommands).toHaveBeenCalledWith(["s1", "s3", "s2"]);
    expect(client.saveCommand.mock.invocationCallOrder[0]).toBeLessThan(
      client.reorderSavedCommands.mock.invocationCallOrder[0],
    );
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("Ctrl+Z on the tab undoes", async () => {
    const { container } = await renderTab();
    await deleteBuild();
    const root = container.querySelector(".atlas-inspector-body");
    if (!root) throw new Error("no tab root");
    fireEvent.keyDown(root, { key: "z", ctrlKey: true });
    await flush();
    expect(client.saveCommand).toHaveBeenCalledWith(restoreInput(SAVED[0]));
    expect(client.reorderSavedCommands).toHaveBeenCalledWith(["s1", "s3", "s2"]);
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("Ctrl+Z inside the filter input does not undo", async () => {
    await renderTab();
    await deleteBuild();
    fireEvent.keyDown(screen.getByPlaceholderText("Filter command or output…"), {
      key: "z",
      ctrlKey: true,
    });
    await flush();
    expect(client.saveCommand).not.toHaveBeenCalled();
    expect(client.reorderSavedCommands).not.toHaveBeenCalled();
    expect(screen.getByRole("status").textContent).toContain("Deleted build");
  });

  it("Backspace or Delete on a focused saved row deletes it", async () => {
    await renderTab();
    const build = savedRow("build");
    build.focus();
    fireEvent.keyDown(build, { key: "Backspace" });
    await flush();
    expect(client.deleteSavedCommand).toHaveBeenLastCalledWith("s1");
    expect(screen.getByRole("status").textContent).toContain("Deleted build");

    const session = savedRow("test-session");
    session.focus();
    fireEvent.keyDown(session, { key: "Delete" });
    await flush();
    expect(client.deleteSavedCommand).toHaveBeenLastCalledWith("s2");
    expect(screen.getByRole("status").textContent).toContain("Deleted test-session");
  });

  it("hides the undo bar after the undo window", async () => {
    vi.useFakeTimers();
    await renderTab();
    await deleteBuild();
    expect(screen.getByRole("status")).toBeTruthy();
    act(() => {
      vi.advanceTimersByTime(UNDO_WINDOW_MS - 1);
    });
    expect(screen.queryByRole("status")).not.toBeNull();
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(screen.queryByRole("status")).toBeNull();
    expect(UNDO_WINDOW_MS).toBe(10_000);
  });

  it("history star on an already-saved command deletes the narrowest-scope entry", async () => {
    const { container } = await renderTab();
    const star = within(historyRow(container, "npm test")).getByRole("button", {
      name: "Unsave command",
    });
    fireEvent.click(star);
    await flush();
    expect(client.deleteSavedCommand).toHaveBeenCalledTimes(1);
    expect(client.deleteSavedCommand).toHaveBeenCalledWith("s2");
    expect(screen.getByRole("status").textContent).toContain("Deleted test-session");
  });
});
