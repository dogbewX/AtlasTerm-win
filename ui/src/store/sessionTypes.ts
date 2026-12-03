export type Axis = "horizontal" | "vertical";
export type GridOrientation = "horizontal" | "vertical";
export type Direction = "left" | "right" | "up" | "down";

export interface AgentRecord {
  kind: string;
  command: string[];
}

export interface Pane {
  id: string;
  cwd: string;
  title: string;
  customTitle: string | null;
  shell: string | null;
  shellArgs: string[];
  shellLabel: string | null;
  agent: AgentRecord | null;
}

export type SplitNode =
  | { type: "pane"; pane: Pane }
  | { type: "empty"; id: string }
  | {
      type: "split";
      id: string;
      axis: Axis;
      ratio: number;
      first: SplitNode;
      second: SplitNode;
    };

export interface Tab {
  id: string;
  title: string | null;
  layout: SplitNode;
  focusedPaneId: string | null;
  zoomedPaneId: string | null;
  isGrid: boolean;
  gridShape: number | null;
  gridOrientation: GridOrientation;
}

export interface Workspace {
  id: string;
  name: string;
  root: string;
  repoRoot: string | null;
  isWorktree: boolean;
  branch: string | null;
  tabs: Tab[];
  selectedTabId: string | null;
  collapsedInSidebar: boolean;
  pinned: boolean;
}

export interface Session {
  v: number;
  workspaces: Workspace[];
  focusedWorkspaceId: string | null;
  sidebarVisible: boolean;
  inspectorVisible: boolean;
  defaultFolder: string | null;
}

export type SidebarEntry =
  | { kind: "section"; sectionId: string }
  | { kind: "repoGroup"; repoRoot: string; name: string; sectionIds: string[] };

export interface SessionStatePayload {
  session: Session;
  sidebar: SidebarEntry[];
  createdId: string | null;
  secondaryId: string | null;
  closedPaneIds: string[];
}

export function collectPanes(node: SplitNode): Pane[] {
  switch (node.type) {
    case "pane":
      return [node.pane];
    case "empty":
      return [];
    case "split":
      return [...collectPanes(node.first), ...collectPanes(node.second)];
  }
}

export function collectCells(
  node: SplitNode,
): Array<{ kind: "pane"; pane: Pane } | { kind: "empty"; id: string }> {
  switch (node.type) {
    case "pane":
      return [{ kind: "pane", pane: node.pane }];
    case "empty":
      return [{ kind: "empty", id: node.id }];
    case "split":
      return [...collectCells(node.first), ...collectCells(node.second)];
  }
}

export function findPaneInNode(node: SplitNode, paneId: string): Pane | null {
  switch (node.type) {
    case "pane":
      return node.pane.id === paneId ? node.pane : null;
    case "empty":
      return null;
    case "split":
      return (
        findPaneInNode(node.first, paneId) ?? findPaneInNode(node.second, paneId)
      );
  }
}

export function pathLeaf(path: string): string {
  const cleaned = path.replace(/[\\/]+$/, "");
  if (!cleaned) {
    return path || "Home";
  }
  const parts = cleaned.split(/[\\/]/);
  return parts[parts.length - 1] || cleaned;
}

export function paneDisplayTitle(pane: Pane): string {
  if (pane.customTitle?.trim()) {
    return pane.customTitle.trim();
  }
  if (pane.title.trim()) {
    return pane.title.trim();
  }
  if (pane.shellLabel?.trim()) {
    return pane.shellLabel.trim();
  }
  return pathLeaf(pane.cwd);
}

export function tabDisplayTitle(tab: Tab): string {
  if (tab.title?.trim()) {
    return tab.title.trim();
  }
  if (tab.gridShape !== null) {
    const cells = collectCells(tab.layout);
    const hasEmpty = cells.some((c) => c.kind === "empty");
    return hasEmpty ? `Layout ${tab.gridShape}` : `Grid · ${tab.gridShape}`;
  }
  if (tab.isGrid) {
    return `Grid · ${collectPanes(tab.layout).length}`;
  }
  const focused =
    (tab.focusedPaneId ? findPaneInNode(tab.layout, tab.focusedPaneId) : null) ??
    collectPanes(tab.layout)[0];
  return focused ? paneDisplayTitle(focused) : "Terminal";
}
