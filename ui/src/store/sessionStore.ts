import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import {
  isTauriRuntime,
  tauriPtyTransport,
  type BootstrapInfo,
  type ShellProfile,
} from "../terminal/PtyClient";
import { terminalManager, type ThemeMode } from "../terminal/TerminalManager";
import type { IntegrationStatus } from "./integrationTypes";
import { sessionClient } from "./SessionClient";
import { useSettingsStore } from "./settingsStore";
import {
  collectPanes,
  findPaneInNode,
  type AgentManifest,
  type Axis,
  type CreateWorktreeRequest,
  type CreateWorktreeResponse,
  type Direction,
  type GridOrientation,
  type PickSlotTarget,
  type RemoveWorktreeResponse,
  type SavedCommandScope,
  type Session,
  type SessionRecord,
  type SessionStatePayload,
  type SessionsWindowParams,
  type SidebarEntry,
  type StopSignal,
  type Tab,
  type Workspace,
} from "./sessionTypes";

export type NewSessionTarget =
  | { kind: "tab"; sectionId?: string; defaultCwd?: string }
  | { kind: "split"; paneId: string; axis: Axis; defaultCwd?: string }
  | { kind: "slot"; tabId: string; slot: number; defaultCwd?: string };

export interface MultilinePastePrompt {
  paneId: string;
  text: string;
}

export interface PaneContextMenuState {
  paneId: string;
  x: number;
  y: number;
}

export interface SectionContextMenuState {
  sectionId: string;
  x: number;
  y: number;
}

export interface NewWorktreeModalState {
  repoSectionId?: string;
}

export interface PaneStatusLineState {
  kind: "progress" | "done" | "hint" | "confirmForceKill" | "error";
  message: string;
  nextSignal?: StopSignal;
  confirmProcessCount?: number;
}

export interface PendingAutoCommand {
  command: string;
  initialPrompt?: string;
}

export type InspectorTab = "info" | "commands";

export interface SavedEditorDraft {
  name: string;
  text: string;
  scope: SavedCommandScope;
}

function readStoredInspectorTab(): InspectorTab {
  try {
    return window.localStorage.getItem("atlas.inspectorTab") === "commands"
      ? "commands"
      : "info";
  } catch {
    return "info";
  }
}

interface SessionStore {
  initialized: boolean;
  bootstrap: BootstrapInfo | null;
  shells: ShellProfile[];
  manifests: AgentManifest[];
  lastShellId: string | null;
  session: Session | null;
  sidebar: SidebarEntry[];
  theme: ThemeMode;
  unreadPaneIds: Record<string, true>;
  newSessionTarget: NewSessionTarget | null;
  newSectionModalOpen: boolean;
  newAgentModalOpen: boolean;
  renamingTabId: string | null;
  multilinePaste: MultilinePastePrompt | null;
  integrationOffer: IntegrationStatus[] | null;
  contextMenu: PaneContextMenuState | null;
  sectionContextMenu: SectionContextMenuState | null;
  newWorktreeModal: NewWorktreeModalState | null;
  removeWorktreeSectionId: string | null;
  paneStatusLines: Record<string, PaneStatusLineState>;
  pendingAutoCommands: Record<string, PendingAutoCommand>;
  inspectorTab: InspectorTab;
  savedEditorDraft: SavedEditorDraft | null;
  registryVersion: number;
  recentSessions: SessionRecord[];

  initialize(): Promise<void>;
  applyPayload(payload: SessionStatePayload): void;
  setTheme(mode: ThemeMode): void;
  markPaneOutput(paneId: string): void;
  clearUnreadForVisiblePanes(): void;

  // Modals & UI chrome
  openNewSessionPicker(target: NewSessionTarget): void;
  closeNewSessionPicker(): void;
  confirmNewSession(opts: {
    shellId: string;
    cwd?: string;
    customTitle?: string;
  }): Promise<void>;
  setNewSectionModalOpen(open: boolean): void;
  setNewAgentModalOpen(open: boolean): void;
  setRenamingTabId(tabId: string | null): void;
  setMultilinePaste(prompt: MultilinePastePrompt | null): void;
  setIntegrationOffer(offer: IntegrationStatus[] | null): void;
  setContextMenu(menu: PaneContextMenuState | null): void;
  setSectionContextMenu(menu: SectionContextMenuState | null): void;

  // Spec 06: managed git worktrees
  openNewWorktreeModal(repoSectionId?: string): void;
  closeNewWorktreeModal(): void;
  openRemoveWorktreeModal(sectionId: string): void;
  closeRemoveWorktreeModal(): void;
  createWorktree(request: CreateWorktreeRequest): Promise<CreateWorktreeResponse>;
  removeWorktree(opts: {
    sectionId?: string;
    path?: string;
    force: boolean;
  }): Promise<RemoveWorktreeResponse>;

  // Phase 3: Agent launch, jump, and Stop Process
  launchAgent(opts: {
    manifestId: string;
    sectionId?: string;
    placement: "tab" | "splitRight";
    shellId?: string;
    initialPrompt?: string;
  }): Promise<void>;
  consumePendingAutoCommand(paneId: string): PendingAutoCommand | null;
  focusNextBlocked(): Promise<void>;
  stopPaneProcess(
    paneId: string,
    signal: StopSignal,
    bypassConfirm?: boolean,
  ): Promise<void>;
  restartAgentInPane(paneId: string, kindId: string): Promise<void>;
  dismissPaneStatus(paneId: string): void;
  showPaneStatusToast(paneId: string, message: string, durationMs?: number): void;

  // Phase 4: Commands tab, Saved commands & Session Registry
  setInspectorTab(tab: InspectorTab): void;
  openCommandsTab(): Promise<void>;
  saveSelectionAsCommand(paneId: string): Promise<void>;
  clearSavedEditorDraft(): void;
  setSectionLoggingDisabled(sectionId: string, disabled: boolean): Promise<void>;
  refreshRecentSessions(): Promise<void>;
  resumeSession(id: string, pickTarget?: PickSlotTarget | null): Promise<void>;
  runSavedCommandInNewTab(text: string, cwd?: string): Promise<void>;
  openSessionsWindow(params?: SessionsWindowParams): Promise<void>;

  // Session intents (delegated to Rust)
  createSection(name: string, defaultFolder?: string): Promise<void>;
  renameSection(sectionId: string, name: string): Promise<void>;
  removeSection(sectionId: string, moveTabsTo?: string | null): Promise<void>;
  focusSection(sectionId: string): Promise<void>;
  focusSectionOffset(delta: number): Promise<void>;
  setSectionCollapsed(sectionId: string, collapsed: boolean): Promise<void>;

  closeTab(tabId: string): Promise<void>;
  selectTab(tabId: string): Promise<void>;
  selectTabOffset(delta: number): Promise<void>;
  selectTabIndex(index: number): Promise<void>;
  renameTab(tabId: string, title: string | null): Promise<void>;
  moveTab(tabId: string, targetSectionId: string): Promise<void>;

  closePane(paneId: string): Promise<void>;
  focusPane(paneId: string): Promise<void>;
  focusPaneDirection(direction: Direction): Promise<void>;
  toggleZoom(paneId: string): Promise<void>;
  setRatio(splitId: string, ratio: number): Promise<void>;
  updatePaneTitle(paneId: string, title: string): Promise<void>;
  renamePane(paneId: string, title: string): Promise<void>;

  setLayout(shape: 2 | 3 | 4, orientation: GridOrientation, sectionId?: string): Promise<void>;
  fillSlot(tabId: string, slot: number, paneId: string): Promise<void>;
  clearSlot(tabId: string, slot: number): Promise<void>;
  expandSession(tabId?: string): Promise<void>;
  arrangeGrid(paneIds: string[]): Promise<void>;

  toggleSidebar(): Promise<void>;
  toggleInspector(): Promise<void>;
}

const DEFAULT_FALLBACK_SHELLS: ShellProfile[] = [
  {
    id: "pwsh",
    name: "PowerShell 7",
    kind: "powerShell7",
    executable: "pwsh.exe",
    args: ["-NoLogo"],
    isDefault: true,
  },
  {
    id: "powershell",
    name: "Windows PowerShell",
    kind: "windowsPowerShell",
    executable: "powershell.exe",
    args: ["-NoLogo"],
    isDefault: false,
  },
  {
    id: "git-bash",
    name: "Git Bash",
    kind: "gitBash",
    executable: "C:\\Program Files\\Git\\bin\\bash.exe",
    args: ["--login", "-i"],
    isDefault: false,
  },
  {
    id: "cmd",
    name: "Command Prompt",
    kind: "cmd",
    executable: "cmd.exe",
    args: [],
    isDefault: false,
  },
];

const stopPollTimers = new Map<string, ReturnType<typeof setInterval>>();

function clearStopPoll(paneId: string) {
  const existing = stopPollTimers.get(paneId);
  if (existing) {
    clearInterval(existing);
    stopPollTimers.delete(paneId);
  }
}

export function getFocusedSection(session: Session | null): Workspace | null {
  if (!session) return null;
  return (
    session.workspaces.find((w) => w.id === session.focusedWorkspaceId) ??
    session.workspaces[0] ??
    null
  );
}

export function getSelectedTab(session: Session | null): Tab | null {
  const section = getFocusedSection(session);
  if (!section) return null;
  return (
    section.tabs.find((t) => t.id === section.selectedTabId) ??
    section.tabs[0] ??
    null
  );
}

function visiblePaneIds(session: Session | null): Set<string> {
  const tab = getSelectedTab(session);
  if (!tab) return new Set();
  if (tab.zoomedPaneId) {
    return new Set([tab.zoomedPaneId]);
  }
  return new Set(collectPanes(tab.layout).map((p) => p.id));
}

function findPaneInSession(session: Session | null, paneId: string) {
  if (!session) return null;
  for (const ws of session.workspaces) {
    for (const tab of ws.tabs) {
      const found = findPaneInNode(tab.layout, paneId);
      if (found) return found;
    }
  }
  return null;
}

export const useSessionStore = create<SessionStore>((set, get) => ({
  initialized: false,
  bootstrap: null,
  shells: DEFAULT_FALLBACK_SHELLS,
  manifests: [],
  lastShellId: null,
  session: null,
  sidebar: [],
  theme: terminalManager.getThemeMode(),
  unreadPaneIds: {},
  newSessionTarget: null,
  newSectionModalOpen: false,
  newAgentModalOpen: false,
  renamingTabId: null,
  multilinePaste: null,
  integrationOffer: null,
  contextMenu: null,
  sectionContextMenu: null,
  newWorktreeModal: null,
  removeWorktreeSectionId: null,
  paneStatusLines: {},
  pendingAutoCommands: {},
  inspectorTab: readStoredInspectorTab(),
  savedEditorDraft: null,
  registryVersion: 0,
  recentSessions: [],

  async initialize() {
    if (get().initialized) {
      return;
    }

    terminalManager.setHooks({
      onOutput: (paneId) => get().markPaneOutput(paneId),
      onTitleChange: (paneId, title) => {
        void get().updatePaneTitle(paneId, title);
      },
      onMultilinePaste: (paneId, text) => {
        set({ multilinePaste: { paneId, text } });
      },
      onClipboardWriteRequest: (paneId, text) => {
        useSettingsStore.getState().requestClipboardWrite(paneId, text);
      },
    });

    let bootstrap: BootstrapInfo | null = null;
    let shells = DEFAULT_FALLBACK_SHELLS;
    let manifests: AgentManifest[] = [];

    if (tauriPtyTransport.isAvailable()) {
      try {
        bootstrap = await tauriPtyTransport.getBootstrapInfo();
        if (bootstrap.availableShells.length > 0) {
          shells = bootstrap.availableShells;
        }
        manifests = await sessionClient.getManifests();
      } catch {
        // Continue with fallback shell list.
      }
    }

    const payload = await sessionClient.get();
    const defaultShell = shells.find((s) => s.isDefault) ?? shells[0] ?? null;

    set({
      initialized: true,
      bootstrap,
      shells,
      manifests,
      lastShellId: defaultShell?.id ?? null,
    });
    void sessionClient.setWindowTheme(get().theme).catch(() => {});
    get().applyPayload(payload);

    if (isTauriRuntime()) {
      void listen<SessionStatePayload>("session-updated", (event) => {
        get().applyPayload(event.payload);
      });
      void listen("registry-changed", () => {
        set((state) => ({ registryVersion: state.registryVersion + 1 }));
        void get().refreshRecentSessions();
      });
      void listen<{ paneId: string; command: string }>(
        "resume-pane-command",
        (event) => {
          const { paneId, command } = event.payload;
          set((state) => ({
            pendingAutoCommands: {
              ...state.pendingAutoCommands,
              [paneId]: { command },
            },
          }));
        },
      );
    }
    void get().refreshRecentSessions();
  },

  applyPayload(payload) {
    for (const closedId of payload.closedPaneIds) {
      clearStopPoll(closedId);
      terminalManager.dispose(closedId);
    }

    const visible = visiblePaneIds(payload.session);
    const prevUnread = get().unreadPaneIds;
    const nextUnread: Record<string, true> = {};
    for (const id of Object.keys(prevUnread)) {
      if (!visible.has(id) && !payload.closedPaneIds.includes(id)) {
        nextUnread[id] = true;
      }
    }

    set({
      session: payload.session,
      sidebar: payload.sidebar,
      unreadPaneIds: nextUnread,
    });
  },

  // Chrome theme only; settingsStore.applyConfig owns the terminal palette.
  setTheme(mode) {
    document.documentElement.dataset.theme = mode;
    void sessionClient.setWindowTheme(mode).catch(() => {});
    set({ theme: mode });
  },

  markPaneOutput(paneId) {
    const visible = visiblePaneIds(get().session);
    if (visible.has(paneId)) {
      return;
    }
    if (!get().unreadPaneIds[paneId]) {
      set((state) => ({
        unreadPaneIds: { ...state.unreadPaneIds, [paneId]: true },
      }));
    }
  },

  clearUnreadForVisiblePanes() {
    const visible = visiblePaneIds(get().session);
    const prev = get().unreadPaneIds;
    let changed = false;
    const next: Record<string, true> = {};
    for (const id of Object.keys(prev)) {
      if (visible.has(id)) {
        changed = true;
      } else {
        next[id] = true;
      }
    }
    if (changed) {
      set({ unreadPaneIds: next });
    }
  },

  openNewSessionPicker(target) {
    set({ newSessionTarget: target, contextMenu: null });
  },

  closeNewSessionPicker() {
    set({ newSessionTarget: null });
  },

  async confirmNewSession({ shellId, cwd, customTitle }) {
    const target = get().newSessionTarget;
    if (!target) {
      return;
    }
    set({ newSessionTarget: null, lastShellId: shellId });

    let payload: SessionStatePayload;
    if (target.kind === "tab") {
      payload = await sessionClient.addTab({
        sectionId: target.sectionId,
        cwd,
        shellId,
        customTitle,
      });
    } else if (target.kind === "split") {
      payload = await sessionClient.splitPane({
        paneId: target.paneId,
        axis: target.axis,
        shellId,
        customTitle,
      });
    } else {
      payload = await sessionClient.createPaneInSlot({
        tabId: target.tabId,
        slot: target.slot,
        cwd,
        shellId,
        customTitle,
      });
    }

    get().applyPayload(payload);
    // Name new sessions as they are created: open the TabBar inline editor on the new tab.
    if (
      target.kind === "tab" &&
      payload.createdId &&
      useSettingsStore.getState().config.name_new_sessions
    ) {
      get().setRenamingTabId(payload.createdId);
      return;
    }
    const focusedPaneId =
      target.kind === "tab" ? payload.secondaryId : payload.createdId;
    if (focusedPaneId) {
      requestAnimationFrame(() => terminalManager.focus(focusedPaneId));
    }
  },

  setNewSectionModalOpen(open) {
    set({ newSectionModalOpen: open, contextMenu: null });
  },

  setNewAgentModalOpen(open) {
    set({ newAgentModalOpen: open, contextMenu: null });
  },

  setRenamingTabId(tabId) {
    set({ renamingTabId: tabId });
  },

  setIntegrationOffer(offer) {
    set({ integrationOffer: offer && offer.length > 0 ? offer : null, contextMenu: null });
  },

  setMultilinePaste(prompt) {
    set({ multilinePaste: prompt });
  },

  setContextMenu(menu) {
    set({ contextMenu: menu });
  },

  setSectionContextMenu(menu) {
    set({ sectionContextMenu: menu, contextMenu: null });
  },

  // ---------------------------------------------------------------------------
  // Spec 06: Managed git worktrees
  // ---------------------------------------------------------------------------

  openNewWorktreeModal(repoSectionId) {
    set({
      newWorktreeModal: repoSectionId ? { repoSectionId } : {},
      sectionContextMenu: null,
      contextMenu: null,
    });
  },

  closeNewWorktreeModal() {
    set({ newWorktreeModal: null });
  },

  openRemoveWorktreeModal(sectionId) {
    set({ removeWorktreeSectionId: sectionId, sectionContextMenu: null, contextMenu: null });
  },

  closeRemoveWorktreeModal() {
    set({ removeWorktreeSectionId: null });
  },

  async createWorktree(request) {
    // Errors propagate so the modal can show them inline and stay open.
    const res = await sessionClient.worktreeCreate(request);
    set({ newWorktreeModal: null });
    get().applyPayload(res.payload);
    if (res.paneId) {
      requestAnimationFrame(() => terminalManager.focus(res.paneId));
    }
    return res;
  },

  async removeWorktree({ sectionId, path, force }) {
    // A `dirty:` error propagates so the modal shows it and stays open.
    const res = await sessionClient.worktreeRemove({ sectionId, path, force });
    set({ removeWorktreeSectionId: null });
    get().applyPayload(res.payload);
    return res;
  },

  // ---------------------------------------------------------------------------
  // Phase 3: Agent Launcher, Jump-to-Next-Blocked & Stop Process
  // ---------------------------------------------------------------------------

  async launchAgent({ manifestId, sectionId, placement, shellId, initialPrompt }) {
    set({ newAgentModalOpen: false });
    const manifest = get().manifests.find((m) => m.id === manifestId);
    const chosenShellId = shellId ?? get().lastShellId ?? undefined;
    const launchCmd = await sessionClient.getAgentLaunchCommand(
      manifestId,
      chosenShellId,
    );

    const session = get().session;
    const tab = getSelectedTab(session);
    const focusedPaneId =
      tab?.focusedPaneId ?? (tab ? collectPanes(tab.layout)[0]?.id : null);

    let payload: SessionStatePayload;
    let newPaneId: string | null = null;

    if (placement === "splitRight" && focusedPaneId) {
      payload = await sessionClient.splitPane({
        paneId: focusedPaneId,
        axis: "horizontal",
        shellId: chosenShellId,
        customTitle: manifest?.displayName,
      });
      newPaneId = payload.createdId;
    } else {
      const targetSection =
        session?.workspaces.find((w) => w.id === sectionId) ??
        getFocusedSection(session);
      payload = await sessionClient.addTab({
        sectionId: targetSection?.id,
        cwd: targetSection?.root,
        shellId: chosenShellId,
        customTitle: manifest?.displayName,
      });
      newPaneId = payload.secondaryId;
    }

    if (newPaneId) {
      set((state) => ({
        pendingAutoCommands: {
          ...state.pendingAutoCommands,
          [newPaneId!]: {
            command: launchCmd,
            initialPrompt: initialPrompt?.trim() || undefined,
          },
        },
      }));
    }

    get().applyPayload(payload);
    if (newPaneId) {
      requestAnimationFrame(() => terminalManager.focus(newPaneId!));
    }
  },

  consumePendingAutoCommand(paneId) {
    const pending = get().pendingAutoCommands[paneId] ?? null;
    if (!pending) {
      return null;
    }
    set((state) => {
      const next = { ...state.pendingAutoCommands };
      delete next[paneId];
      return { pendingAutoCommands: next };
    });
    return pending;
  },

  async focusNextBlocked() {
    const payload = await sessionClient.focusNextBlocked();
    get().applyPayload(payload);
    if (payload.createdId) {
      requestAnimationFrame(() => terminalManager.focus(payload.createdId!));
    }
  },

  dismissPaneStatus(paneId) {
    clearStopPoll(paneId);
    set((state) => {
      const next = { ...state.paneStatusLines };
      delete next[paneId];
      return { paneStatusLines: next };
    });
  },

  async stopPaneProcess(paneId, signal, bypassConfirm = false) {
    if (!tauriPtyTransport.isAvailable()) {
      return;
    }
    clearStopPoll(paneId);

    // Spec 30: Force Kill with > 3 processes prompts inline before killing.
    if (signal === "kill" && !bypassConfirm) {
      const targets = await sessionClient.getPaneProcesses(paneId).catch(() => null);
      if (targets && targets.all.length > 3) {
        set((state) => ({
          paneStatusLines: {
            ...state.paneStatusLines,
            [paneId]: {
              kind: "confirmForceKill",
              message: `Force kill ${targets.all.length} processes?`,
              confirmProcessCount: targets.all.length,
            },
          },
        }));
        return;
      }
    }

    const label =
      signal === "interrupt"
        ? "Interrupt"
        : signal === "terminate"
          ? "Terminate"
          : "Force Kill";

    try {
      const res = await sessionClient.stopPaneProcess(paneId, signal);
      const others = Math.max(0, res.totalTargets - 1);
      const treeLabel =
        others > 0 ? `${res.leaderName} + ${others}` : res.leaderName;

      if (res.runningPids.length === 0) {
        set((state) => ({
          paneStatusLines: {
            ...state.paneStatusLines,
            [paneId]: { kind: "done", message: "All stopped" },
          },
        }));
        setTimeout(() => {
          if (get().paneStatusLines[paneId]?.kind === "done") {
            get().dismissPaneStatus(paneId);
          }
        }, 4000);
        return;
      }

      set((state) => ({
        paneStatusLines: {
          ...state.paneStatusLines,
          [paneId]: {
            kind: "progress",
            message: `Sent ${label} to ${treeLabel} — ${res.runningPids.length} running`,
          },
        },
      }));

      // Poll every 500 ms for up to 10 s (Spec 30).
      const startedAt = Date.now();
      const targetPids = res.targetPids;
      const timer = setInterval(async () => {
        const alive = await sessionClient
          .checkPidsAlive(targetPids)
          .catch(() => [] as number[]);

        if (alive.length === 0) {
          clearStopPoll(paneId);
          set((state) => ({
            paneStatusLines: {
              ...state.paneStatusLines,
              [paneId]: { kind: "done", message: "All stopped" },
            },
          }));
          setTimeout(() => {
            if (get().paneStatusLines[paneId]?.kind === "done") {
              get().dismissPaneStatus(paneId);
            }
          }, 4000);
          return;
        }

        const elapsed = Date.now() - startedAt;
        if (elapsed >= 10_000) {
          clearStopPoll(paneId);
          if (signal === "interrupt") {
            set((state) => ({
              paneStatusLines: {
                ...state.paneStatusLines,
                [paneId]: {
                  kind: "hint",
                  message: `${alive.length} still running — try Terminate`,
                  nextSignal: "terminate",
                },
              },
            }));
          } else if (signal === "terminate") {
            set((state) => ({
              paneStatusLines: {
                ...state.paneStatusLines,
                [paneId]: {
                  kind: "hint",
                  message: `${alive.length} still running — try Force Kill`,
                  nextSignal: "kill",
                },
              },
            }));
          } else {
            set((state) => ({
              paneStatusLines: {
                ...state.paneStatusLines,
                [paneId]: {
                  kind: "error",
                  message: `${alive.length} could not be stopped (${alive.join(", ")})`,
                },
              },
            }));
          }
          return;
        }

        set((state) => ({
          paneStatusLines: {
            ...state.paneStatusLines,
            [paneId]: {
              kind: "progress",
              message: `Sent ${label} to ${treeLabel} — ${alive.length} running`,
            },
          },
        }));
      }, 500);

      stopPollTimers.set(paneId, timer);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      set((state) => ({
        paneStatusLines: {
          ...state.paneStatusLines,
          [paneId]: { kind: "error", message: msg },
        },
      }));
      setTimeout(() => get().dismissPaneStatus(paneId), 4000);
    }
  },

  async restartAgentInPane(paneId, kindId) {
    await get().stopPaneProcess(paneId, "terminate", true);
    const launchCmd = await sessionClient.getAgentLaunchCommand(kindId);
    setTimeout(() => {
      void tauriPtyTransport.writePane(paneId, `${launchCmd}\r`);
    }, 600);
  },

  // ---------------------------------------------------------------------------
  // Session intents
  // ---------------------------------------------------------------------------

  async createSection(name, defaultFolder) {
    const payload = await sessionClient.createSection(name, defaultFolder);
    get().applyPayload(payload);
  },

  async renameSection(sectionId, name) {
    const payload = await sessionClient.renameSection(sectionId, name);
    get().applyPayload(payload);
  },

  async removeSection(sectionId, moveTabsTo) {
    const payload = await sessionClient.removeSection(sectionId, moveTabsTo);
    get().applyPayload(payload);
  },

  async focusSection(sectionId) {
    const payload = await sessionClient.focusSection(sectionId);
    get().applyPayload(payload);
  },

  async focusSectionOffset(delta) {
    const payload = await sessionClient.focusSectionOffset(delta);
    get().applyPayload(payload);
  },

  async setSectionCollapsed(sectionId, collapsed) {
    const payload = await sessionClient.setSectionCollapsed(sectionId, collapsed);
    get().applyPayload(payload);
  },

  async closeTab(tabId) {
    const payload = await sessionClient.closeTab(tabId);
    get().applyPayload(payload);
  },

  async selectTab(tabId) {
    const payload = await sessionClient.selectTab(tabId);
    get().applyPayload(payload);
    const tab = getSelectedTab(payload.session);
    if (tab?.focusedPaneId) {
      const focused = findPaneInSession(payload.session, tab.focusedPaneId);
      if (focused?.agent?.state === "done") {
        const seen = await sessionClient.markAgentSeen(focused.id);
        get().applyPayload(seen);
      }
      requestAnimationFrame(() => terminalManager.focus(tab.focusedPaneId!));
    }
  },

  async selectTabOffset(delta) {
    const payload = await sessionClient.selectTabOffset(delta);
    get().applyPayload(payload);
  },

  async selectTabIndex(index) {
    const payload = await sessionClient.selectTabIndex(index);
    get().applyPayload(payload);
  },

  async renameTab(tabId, title) {
    const payload = await sessionClient.renameTab(tabId, title);
    get().applyPayload(payload);
  },

  async moveTab(tabId, targetSectionId) {
    const payload = await sessionClient.moveTab(tabId, targetSectionId);
    get().applyPayload(payload);
  },

  async closePane(paneId) {
    const payload = await sessionClient.closePane(paneId);
    get().applyPayload(payload);
  },

  async focusPane(paneId) {
    const payload = await sessionClient.focusPane(paneId);
    get().applyPayload(payload);
    const pane = findPaneInSession(payload.session, paneId);
    if (pane?.agent?.state === "done") {
      const seen = await sessionClient.markAgentSeen(paneId);
      get().applyPayload(seen);
    }
    terminalManager.focus(paneId);
  },

  async focusPaneDirection(direction) {
    const payload = await sessionClient.focusPaneDirection(direction);
    get().applyPayload(payload);
    const tab = getSelectedTab(payload.session);
    if (tab?.focusedPaneId) {
      terminalManager.focus(tab.focusedPaneId);
    }
  },

  async toggleZoom(paneId) {
    const payload = await sessionClient.toggleZoom(paneId);
    get().applyPayload(payload);
  },

  async setRatio(splitId, ratio) {
    const payload = await sessionClient.setRatio(splitId, ratio);
    get().applyPayload(payload);
  },

  async updatePaneTitle(paneId, title) {
    if (!tauriPtyTransport.isAvailable()) {
      return;
    }
    const payload = await sessionClient.updatePane({ paneId, title });
    get().applyPayload(payload);
  },

  async renamePane(paneId, title) {
    const payload = await sessionClient.updatePane({
      paneId,
      customTitle: title.trim(),
    });
    get().applyPayload(payload);
  },

  async setLayout(shape, orientation, sectionId) {
    const payload = await sessionClient.setLayout(shape, orientation, sectionId);
    get().applyPayload(payload);
  },

  async fillSlot(tabId, slot, paneId) {
    const payload = await sessionClient.fillSlot(tabId, slot, paneId);
    get().applyPayload(payload);
    requestAnimationFrame(() => terminalManager.focus(paneId));
  },

  async clearSlot(tabId, slot) {
    const payload = await sessionClient.clearSlot(tabId, slot);
    get().applyPayload(payload);
  },

  async expandSession(tabId) {
    const payload = await sessionClient.expandSession(tabId);
    get().applyPayload(payload);
  },

  async arrangeGrid(paneIds) {
    const payload = await sessionClient.arrangeGrid(paneIds);
    get().applyPayload(payload);
  },

  async toggleSidebar() {
    const payload = await sessionClient.toggleSidebar();
    get().applyPayload(payload);
  },

  async toggleInspector() {
    const payload = await sessionClient.toggleInspector();
    get().applyPayload(payload);
  },

  showPaneStatusToast(paneId, message, durationMs = 4000) {
    set((state) => ({
      paneStatusLines: {
        ...state.paneStatusLines,
        [paneId]: { kind: "done", message },
      },
    }));
    setTimeout(() => {
      const current = get().paneStatusLines[paneId];
      if (current?.message === message) {
        get().dismissPaneStatus(paneId);
      }
    }, durationMs);
  },

  setInspectorTab(tab) {
    try {
      window.localStorage.setItem("atlas.inspectorTab", tab);
    } catch {
      // Ignore storage errors.
    }
    set({ inspectorTab: tab });
  },

  async openCommandsTab() {
    get().setInspectorTab("commands");
    if (get().session && !get().session?.inspectorVisible) {
      await get().toggleInspector();
    }
  },

  async saveSelectionAsCommand(paneId) {
    const raw = terminalManager.getSelection(paneId);
    if (!raw.trim()) {
      return;
    }
    const cleaned = await sessionClient.selectionToCommand(raw);
    if (!cleaned.text.trim()) {
      return;
    }
    set({
      savedEditorDraft: {
        name: cleaned.defaultName,
        text: cleaned.text,
        scope: "all",
      },
    });
    await get().openCommandsTab();
  },

  clearSavedEditorDraft() {
    set({ savedEditorDraft: null });
  },

  async setSectionLoggingDisabled(sectionId, disabled) {
    const payload = await sessionClient.setSectionLoggingDisabled(
      sectionId,
      disabled,
    );
    get().applyPayload(payload);
  },

  async refreshRecentSessions() {
    try {
      const recent = await sessionClient.recentRegistrySessions(5);
      set({ recentSessions: recent });
    } catch {
      // Ignore if backend unavailable.
    }
  },

  async resumeSession(id, pickTarget) {
    const res = await sessionClient.resumeRegistrySession(id, pickTarget ?? null);
    if (res.sessionPayload) {
      get().applyPayload(res.sessionPayload);
    }
    if (res.paneId && res.resumeLine) {
      set((state) => ({
        pendingAutoCommands: {
          ...state.pendingAutoCommands,
          [res.paneId!]: { command: res.resumeLine! },
        },
      }));
    }
    if (res.paneId) {
      requestAnimationFrame(() => terminalManager.focus(res.paneId!));
    }
  },

  async runSavedCommandInNewTab(text, cwd) {
    const section = getFocusedSection(get().session);
    const payload = await sessionClient.addTab({
      sectionId: section?.id,
      cwd: cwd ?? section?.root,
      shellId: get().lastShellId ?? undefined,
    });
    const newPaneId = payload.secondaryId;
    if (newPaneId) {
      set((state) => ({
        pendingAutoCommands: {
          ...state.pendingAutoCommands,
          [newPaneId]: { command: text },
        },
      }));
    }
    get().applyPayload(payload);
  },

  async openSessionsWindow(params) {
    await sessionClient.openSessionsWindow({
      ...params,
      theme: get().theme,
    });
  },
}));
