// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";

vi.mock("../store/SessionClient", () => ({
  sessionClient: {},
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

import { useSessionStore } from "../store/sessionStore";
import type { Pane, Session, Tab, Workspace } from "../store/sessionTypes";
import { RENAME_SECTION_EVENT, SectionContextMenu } from "./SectionContextMenu";
import { Sidebar } from "./Sidebar";

// Older jsdom builds lack PointerEvent; fall back to MouseEvent so button/clientX survive.
if (typeof window.PointerEvent === "undefined") {
  class PointerEventPolyfill extends MouseEvent {}
  (window as unknown as { PointerEvent: typeof MouseEvent }).PointerEvent =
    PointerEventPolyfill;
}

function pane(id: string, customTitle: string | null): Pane {
  return {
    id,
    cwd: "C:\\work",
    title: "",
    customTitle,
    shell: null,
    shellArgs: [],
    shellLabel: "PowerShell",
    agent: null,
  };
}

const sessionTab: Tab = {
  id: "tab1",
  title: "My Session",
  layout: { type: "pane", pane: pane("p1", null) },
  focusedPaneId: "p1",
  zoomedPaneId: null,
  isGrid: false,
  gridShape: null,
  gridOrientation: "horizontal",
};

const layoutTab: Tab = {
  id: "tab2",
  title: "Grid Tab",
  layout: {
    type: "split",
    id: "split1",
    axis: "horizontal",
    ratio: 0.5,
    first: { type: "pane", pane: pane("p2", "Left Pane") },
    second: { type: "pane", pane: pane("p3", "Right Pane") },
  },
  focusedPaneId: "p2",
  zoomedPaneId: null,
  isGrid: false,
  gridShape: null,
  gridOrientation: "horizontal",
};

const section: Workspace = {
  id: "ws1",
  name: "Alpha",
  root: "C:\\work",
  repoRoot: null,
  isWorktree: false,
  branch: null,
  tabs: [sessionTab, layoutTab],
  selectedTabId: "tab1",
  collapsedInSidebar: false,
  pinned: false,
};

const session: Session = {
  v: 1,
  workspaces: [section],
  focusedWorkspaceId: "ws1",
  sidebarVisible: true,
  inspectorVisible: false,
  defaultFolder: null,
};

let actions: {
  focusSection: Mock;
  focusPane: Mock;
  selectTab: Mock;
  renameSection: Mock;
  renameTab: Mock;
  renamePane: Mock;
};

function advance(ms: number) {
  act(() => {
    vi.advanceTimersByTime(ms);
  });
}

function rowFor(text: string, selector: string): HTMLElement {
  const row = screen.getByText(text).closest<HTMLElement>(selector);
  if (!row) throw new Error(`no row for ${text}`);
  return row;
}

const sectionRow = () => rowFor("Alpha", ".atlas-sb-section-row");
const sessionRow = () => rowFor("My Session", ".atlas-sb-item");
const paneRow = () => rowFor("Left Pane", ".atlas-sb-slot-pane");

function press(el: HTMLElement, x = 10, y = 10) {
  fireEvent.pointerDown(el, { button: 0, clientX: x, clientY: y });
}

function holdToRename(el: HTMLElement) {
  press(el);
  advance(3000);
}

function renameInput(label: string): HTMLInputElement {
  return screen.getByLabelText(label) as HTMLInputElement;
}

beforeEach(() => {
  vi.useFakeTimers();
  window.localStorage.clear();
  actions = {
    focusSection: vi.fn(),
    focusPane: vi.fn(),
    selectTab: vi.fn(),
    renameSection: vi.fn(),
    renameTab: vi.fn(),
    renamePane: vi.fn(),
  };
  useSessionStore.setState({
    session,
    sidebar: [{ kind: "section", sectionId: "ws1" }],
    unreadPaneIds: {},
    recentSessions: [],
    sectionContextMenu: null,
    ...actions,
  });
  render(
    <>
      <Sidebar />
      <SectionContextMenu />
    </>,
  );
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("Sidebar hold-to-rename", () => {
  it("shows hold progress after 150 ms and opens a prefilled rename input at 3 s", () => {
    const row = sectionRow();
    press(row);
    advance(149);
    expect(row.classList.contains("is-holding")).toBe(false);
    advance(1);
    expect(row.classList.contains("is-holding")).toBe(true);
    advance(2849);
    expect(screen.queryByLabelText("Rename section")).toBeNull();
    advance(1);
    expect(renameInput("Rename section").value).toBe("Alpha");
    expect(row.classList.contains("is-holding")).toBe(false);
  });

  it("swallows the click that follows release after a fire", () => {
    const row = sectionRow();
    holdToRename(row);
    fireEvent.pointerUp(row);
    fireEvent.click(row);
    expect(actions.focusSection).not.toHaveBeenCalled();
    expect(renameInput("Rename section")).toBeTruthy();
  });

  it("cancels when the pointer moves more than 4 px", () => {
    const row = sectionRow();
    press(row, 10, 10);
    fireEvent.pointerMove(row, { clientX: 13, clientY: 10 });
    advance(150);
    expect(row.classList.contains("is-holding")).toBe(true);
    fireEvent.pointerMove(row, { clientX: 16, clientY: 10 });
    expect(row.classList.contains("is-holding")).toBe(false);
    advance(3000);
    expect(screen.queryByLabelText("Rename section")).toBeNull();
  });

  it("cancels on early release and the click still activates the row", () => {
    const row = sectionRow();
    press(row);
    advance(150);
    expect(row.classList.contains("is-holding")).toBe(true);
    fireEvent.pointerUp(row);
    expect(row.classList.contains("is-holding")).toBe(false);
    advance(3000);
    expect(screen.queryByLabelText("Rename section")).toBeNull();
    fireEvent.click(row);
    expect(actions.focusSection).toHaveBeenCalledWith("ws1");
  });

  it("Enter commits renameSection", () => {
    holdToRename(sectionRow());
    const input = renameInput("Rename section");
    fireEvent.change(input, { target: { value: "  Beta  " } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(actions.renameSection).toHaveBeenCalledWith("ws1", "Beta");
    expect(screen.queryByLabelText("Rename section")).toBeNull();
  });

  it("Escape cancels without renaming", () => {
    holdToRename(sectionRow());
    const input = renameInput("Rename section");
    fireEvent.change(input, { target: { value: "Beta" } });
    fireEvent.keyDown(input, { key: "Escape" });
    expect(screen.queryByLabelText("Rename section")).toBeNull();
    expect(actions.renameSection).not.toHaveBeenCalled();
    expect(screen.getByText("Alpha")).toBeTruthy();
  });

  it("session row commit with empty text clears the title", () => {
    holdToRename(sessionRow());
    const input = renameInput("Rename session");
    expect(input.value).toBe("My Session");
    fireEvent.change(input, { target: { value: "   " } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(actions.renameTab).toHaveBeenCalledWith("tab1", null);
  });

  it("pane row commit calls renamePane", () => {
    holdToRename(paneRow());
    const input = renameInput("Rename pane");
    expect(input.value).toBe("Left Pane");
    fireEvent.change(input, { target: { value: "Build Pane" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(actions.renamePane).toHaveBeenCalledWith("p2", "Build Pane");
  });

  it("context menu Rename… opens the input", () => {
    fireEvent.contextMenu(sectionRow());
    fireEvent.click(screen.getByRole("button", { name: "Rename…" }));
    expect(renameInput("Rename section").value).toBe("Alpha");
  });

  it("RENAME_SECTION_EVENT opens the input", () => {
    act(() => {
      window.dispatchEvent(new CustomEvent(RENAME_SECTION_EVENT, { detail: "ws1" }));
    });
    expect(renameInput("Rename section").value).toBe("Alpha");
  });

  it("Enter on the sidebar renames the last-clicked row", () => {
    fireEvent.click(sessionRow());
    expect(actions.focusPane).toHaveBeenCalledWith("p1");
    const aside = document.querySelector("aside");
    if (!aside) throw new Error("no sidebar");
    fireEvent.keyDown(aside, { key: "Enter" });
    expect(renameInput("Rename session").value).toBe("My Session");
  });

  it("Enter on the sidebar falls back to the focused section", () => {
    const aside = document.querySelector("aside");
    if (!aside) throw new Error("no sidebar");
    fireEvent.keyDown(aside, { key: "Enter" });
    expect(renameInput("Rename section").value).toBe("Alpha");
  });
});
