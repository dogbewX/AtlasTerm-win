export type Axis = "horizontal" | "vertical";
export type GridOrientation = "horizontal" | "vertical";
export type Direction = "left" | "right" | "up" | "down";

export type AgentState = "working" | "blocked" | "done" | "idle" | "unknown";
export type StopSignal = "interrupt" | "terminate" | "kill";

export interface AgentRecord {
  kindId: string;
  displayName: string;
  state: AgentState;
  sinceEpochMs: number;
  reason: string;
  pid: number | null;
  commandLine: string;
  command: string[];
}

export interface AgentManifest {
  id: string;
  displayName: string;
  version?: number | null;
  processNames: string[];
  launchCommand: string[];
  resumeCommand?: string[] | null;
}

export interface AgentRuleEvaluation {
  state: AgentState;
  regex: string;
  note: string | null;
  matched: boolean;
  excerpt: string | null;
}

export interface AgentTransitionRecord {
  timestampMs: number;
  from: AgentState;
  to: AgentState;
  reason: string;
}

export interface AgentExplanation {
  kindId: string;
  displayName: string;
  pid: number;
  commandLine: string;
  matchRule: string;
  state: AgentState;
  reason: string;
  rules: AgentRuleEvaluation[];
  fallbackReason: string | null;
  transitions: AgentTransitionRecord[];
}

export interface ProcessInfoRecord {
  pid: number;
  ppid: number;
  name: string;
  commandLine: string;
  startTimeMs: number;
  envAgentHint?: string | null;
}

export interface StopTargets {
  leader: ProcessInfoRecord;
  all: ProcessInfoRecord[];
}

export interface StopResult {
  signal: StopSignal;
  leaderName: string;
  totalTargets: number;
  signalled: number;
  failed: Array<[number, string]>;
  targetPids: number[];
  runningPids: number[];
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
  loggingDisabled?: boolean;
  worktreeBootstrap?: WorktreeBootstrapState | null;
}

/** Mirrors Rust `WorktreeBootstrapState` (persisted on managed worktree sections). */
export interface WorktreeBootstrapState {
  env: Record<string, string>;
  setup: string | null;
  copied: number;
  linked: string[];
  skipped: number;
  configSource: string | null;
}

/** Mirrors Rust `GitStatus` (`git status --porcelain=v2 --branch`). */
export interface GitStatus {
  branch: string;
  upstream: boolean;
  ahead: number;
  behind: number;
  dirtyCount: number;
}

/** Mirrors Rust `WorktreeInfo` (`git worktree list --porcelain`), annotated with its section. */
export interface WorktreeInfo {
  path: string;
  head: string | null;
  branch: string | null;
  isMain: boolean;
  isBare: boolean;
  detached: boolean;
  locked: boolean;
  prunable: boolean;
  sectionId?: string | null;
}

export interface BootstrapConfig {
  copy: string[];
  link: string[];
  setup: string | null;
  env: Record<string, string>;
  source: string;
  warnings: string[];
}

export type BootstrapSkipReason = "escapesRepo" | "sourceMissing" | "destinationExists";

/** Externally tagged Rust `BootstrapAction`. */
export type BootstrapAction =
  | { copy: { src: string; dst: string } }
  | { link: { src: string; dst: string } }
  | { setup: string }
  | { skip: { path: string; reason: BootstrapSkipReason } };

export interface BootstrapPlan {
  repoRoot: string;
  worktreeRoot: string;
  actions: BootstrapAction[];
}

export interface BootstrapPreview {
  destination: string;
  config: BootstrapConfig | null;
  plan: BootstrapPlan;
}

export type BootstrapLinkKind = "symlink" | "junction" | "hardlink" | "copy";

export interface BootstrapReport {
  copied: string[];
  linked: Array<{ path: string; kind: BootstrapLinkKind }>;
  skipped: Array<{ path: string; reason: BootstrapSkipReason }>;
  setup: string | null;
  failed?: Array<{ path: string; message: string }>;
}

export interface CreateWorktreeRequest {
  repo: string;
  branch: string;
  base?: string | null;
  location?: string | null;
  bootstrap?: boolean | null;
  agent?: string | null;
  shellId?: string | null;
}

export interface CreateWorktreeResponse {
  payload: SessionStatePayload;
  path: string;
  sectionId: string;
  paneId: string;
  report: BootstrapReport | null;
}

export interface OpenWorktreeResponse {
  payload: SessionStatePayload;
  path: string;
  sectionId: string;
  paneId: string | null;
  focusedExisting: boolean;
}

export interface RemoveWorktreeResponse {
  payload: SessionStatePayload;
  path: string;
  sectionId: string | null;
  unlinked: string[];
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

function friendlyExecutableTitle(raw: string, fallbackShellLabel: string | null): string {
  const trimmed = raw.trim();
  // Windows shells often emit their full executable path as OSC 0 title (e.g. C:\Program Files\...\pwsh.exe).
  if (/^[a-zA-Z]:\\.*\.exe$/i.test(trimmed)) {
    if (fallbackShellLabel?.trim()) {
      return fallbackShellLabel.trim();
    }
    const leaf = pathLeaf(trimmed).toLowerCase();
    if (leaf === "pwsh.exe") return "PowerShell 7";
    if (leaf === "powershell.exe") return "Windows PowerShell";
    if (leaf === "cmd.exe") return "Command Prompt";
    if (leaf === "bash.exe") return "Git Bash";
    if (leaf === "wsl.exe") return "WSL";
    return pathLeaf(trimmed);
  }
  return trimmed;
}

export function paneDisplayTitle(pane: Pane): string {
  if (pane.customTitle?.trim()) {
    return pane.customTitle.trim();
  }
  if (pane.title.trim()) {
    return friendlyExecutableTitle(pane.title, pane.shellLabel);
  }
  if (pane.agent?.displayName) {
    return pane.agent.displayName;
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

// -----------------------------------------------------------------------------
// Agent State Rollup & AtlasKit Elapsed Formatting (Phase 3)
// -----------------------------------------------------------------------------

export function agentSeverity(state: AgentState): number {
  switch (state) {
    case "blocked":
      return 4;
    case "done":
      return 3;
    case "working":
      return 2;
    case "idle":
      return 1;
    default:
      return 0;
  }
}

export function rollUpAgentStates(states: AgentState[]): AgentState | null {
  if (states.length === 0) {
    return null;
  }
  return states.reduce((worst, next) =>
    agentSeverity(next) > agentSeverity(worst) ? next : worst,
  );
}

export function tabAgentRollup(tab: Tab): AgentState | null {
  const states = collectPanes(tab.layout)
    .map((p) => p.agent?.state)
    .filter((s): s is AgentState => Boolean(s));
  return rollUpAgentStates(states);
}

export function sectionAgentRollup(section: Workspace): AgentState | null {
  const states: AgentState[] = [];
  for (const tab of section.tabs) {
    for (const pane of collectPanes(tab.layout)) {
      if (pane.agent) {
        states.push(pane.agent.state);
      }
    }
  }
  return rollUpAgentStates(states);
}

export function sectionBlockedCount(section: Workspace): number {
  let count = 0;
  for (const tab of section.tabs) {
    for (const pane of collectPanes(tab.layout)) {
      if (pane.agent?.state === "blocked") {
        count += 1;
      }
    }
  }
  return count;
}

export function sessionAgentCounts(session: Session | null): {
  blocked: number;
  done: number;
  working: number;
} {
  let blocked = 0;
  let done = 0;
  let working = 0;
  if (!session) return { blocked, done, working };
  for (const ws of session.workspaces) {
    for (const tab of ws.tabs) {
      for (const pane of collectPanes(tab.layout)) {
        if (!pane.agent) continue;
        if (pane.agent.state === "blocked") blocked += 1;
        else if (pane.agent.state === "done") done += 1;
        else if (pane.agent.state === "working") working += 1;
      }
    }
  }
  return { blocked, done, working };
}

/**
 * Formats elapsed time matching AtlasKit `ElapsedFormat`:
 * `"42s"`, `"1:05"`, `"1h 05m"`, `"18h"`, `"2d 03h"`.
 */
export function formatElapsed(sinceEpochMs: number, nowMs: number = Date.now()): string {
  const totalSeconds = Math.max(0, Math.floor((nowMs - sinceEpochMs) / 1000));
  if (totalSeconds < 60) {
    return `${totalSeconds}s`;
  }
  const minutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  if (minutes < 60) {
    return `${minutes}:${String(seconds).padStart(2, "0")}`;
  }
  const hours = Math.floor(minutes / 60);
  const remMinutes = minutes % 60;
  if (hours < 24) {
    return remMinutes > 0
      ? `${hours}h ${String(remMinutes).padStart(2, "0")}m`
      : `${hours}h`;
  }
  const days = Math.floor(hours / 24);
  const remHours = hours % 24;
  return `${days}d ${String(remHours).padStart(2, "0")}h`;
}

// -----------------------------------------------------------------------------
// Phase 4: SQLite Registry, Command Log & Saved Commands
// -----------------------------------------------------------------------------

export type SessionEndReason = "exited" | "pane_closed" | "killed" | "app_quit";

export interface SessionRecord {
  id: string;
  agentKind: string;
  sessionRef: string | null;
  resumeCommand: string[] | null;
  launchCommand: string[];
  workspaceName: string;
  workspaceRoot: string;
  repoRoot: string | null;
  branchStart: string | null;
  branchLast: string | null;
  cwd: string;
  panePublicId: string | null;
  title: string | null;
  summary: string | null;
  startedAt: number;
  lastActiveAt: number;
  endedAt: number | null;
  lastState: AgentState;
  endReason: SessionEndReason | null;
  timesResumed: number;
  resumedAt: number | null;
  loggingDisabled: boolean;
}

export interface SessionQuery {
  kinds?: string[];
  workspaceRoot?: string;
  since?: number;
  text?: string;
  onlyOpen?: boolean;
  onlyResumable?: boolean;
  limit?: number;
  offset?: number;
}

export interface ShellCommandRecord {
  id: number;
  sessionId: string;
  seq: number;
  startedAt: number;
  endedAt: number | null;
  cwd: string;
  command: string;
  exitCode: number | null;
  output: string | null;
  outputBytes: number;
  truncated: boolean;
}

export interface ShellCommandWithSession extends ShellCommandRecord {
  sessionTitle: string | null;
  agentKind: string | null;
  workspaceName: string | null;
}

export interface RankedCommand {
  command: string;
  count: number;
  lastRun: ShellCommandRecord;
}

export type SavedCommandScope = "session" | "section" | "all";

export interface SavedCommand {
  id: string;
  scope: SavedCommandScope;
  owner: string | null;
  name: string;
  text: string;
  sort: number;
  createdAt: number;
  updatedAt: number;
  sourceCommandId: number | null;
}

export interface PaneCommandsPayload {
  sessionId: string | null;
  loggingDisabled: boolean;
  commands: ShellCommandRecord[];
  recentUnique: ShellCommandRecord[];
  savedSourceIds: number[];
}

export interface SaveCommandInput {
  id?: string | null;
  scope: SavedCommandScope;
  owner?: string | null;
  name: string;
  text: string;
  sourceCommandId?: number | null;
}

export interface SelectionToCommandPayload {
  text: string;
  defaultName: string;
}

export interface PickSlotTarget {
  sectionId: string;
  tabId: string;
  slot: number;
}

export interface SessionsWindowParams {
  tab?: "sessions" | "commands";
  search?: string;
  sessionId?: string;
  pickTarget?: PickSlotTarget | null;
  theme?: "dark" | "light";
}

export type ResumeTarget =
  | { kind: "focusPane"; paneId: string }
  | { kind: "newTab"; workspaceId: string }
  | { kind: "newWorkspace"; root: string }
  | { kind: "missingRoot"; root: string };

export interface ResumeSessionResponse {
  target: ResumeTarget;
  sessionPayload: SessionStatePayload | null;
  paneId: string | null;
  resumeLine: string | null;
}

export function isSessionResumable(record: SessionRecord): boolean {
  return (
    record.agentKind === "shell" ||
    (record.sessionRef !== null && record.resumeCommand !== null)
  );
}

export function sessionRecordDisplayTitle(record: SessionRecord): string {
  if (record.title?.trim()) {
    return record.title.trim();
  }
  const kindLabel = record.agentKind === "shell" ? "Shell" : record.agentKind;
  const shortRef = (record.sessionRef ?? record.id).slice(0, 8);
  return `${kindLabel} · ${shortRef}`;
}

export function formatRelativeTime(epochSeconds: number, nowMs: number = Date.now()): string {
  const diffSec = Math.max(0, Math.floor(nowMs / 1000 - epochSeconds));
  if (diffSec < 45) return "just now";
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  if (days < 30) return `${days}d ago`;
  const months = Math.floor(days / 30);
  return `${months}mo ago`;
}

export function formatDuration(seconds: number | null): string {
  if (seconds === null || !Number.isFinite(seconds)) return "…";
  if (seconds < 1) return `${Math.round(seconds * 1000)}ms`;
  if (seconds < 60) return `${seconds.toFixed(1)}s`;
  const mins = Math.floor(seconds / 60);
  const rem = Math.floor(seconds % 60);
  if (mins < 60) return `${mins}m ${rem}s`;
  const hrs = Math.floor(mins / 60);
  return `${hrs}h ${mins % 60}m`;
}
