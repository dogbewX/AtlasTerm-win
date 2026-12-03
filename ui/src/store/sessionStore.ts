import { create } from "zustand";
import {
  tauriPtyTransport,
  type BootstrapInfo,
  type ShellProfile,
} from "../terminal/PtyClient";
import { terminalManager, type ThemeMode } from "../terminal/TerminalManager";
import { sessionClient } from "./SessionClient";
import {
  collectPanes,
  type Axis,
  type Direction,
  type GridOrientation,
  type Session,
  type SessionStatePayload,
  type SidebarEntry,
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

interface SessionStore {
  initialized: boolean;
  bootstrap: BootstrapInfo | null;
  shells: ShellProfile[];
  lastShellId: string | null;
  session: Session | null;
  sidebar: SidebarEntry[];
  theme: ThemeMode;
  unreadPaneIds: Record<string, true>;
  newSessionTarget: NewSessionTarget | null;
  newSectionModalOpen: boolean;
  renamingTabId: string | null;
  multilinePaste: MultilinePastePrompt | null;
  contextMenu: PaneContextMenuState | null;

  initialize(): Promise<void>;
  applyPayload(payload: SessionStatePayload): void;
  setTheme(mode: ThemeMode): void;
  toggleTheme(): void;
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
  setRenamingTabId(tabId: string | null): void;
  setMultilinePaste(prompt: MultilinePastePrompt | null): void;
  setContextMenu(menu: PaneContextMenuState | null): void;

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

export const useSessionStore = create<SessionStore>((set, get) => ({
  initialized: false,
  bootstrap: null,
  shells: DEFAULT_FALLBACK_SHELLS,
  lastShellId: null,
  session: null,
  sidebar: [],
  theme: terminalManager.getThemeMode(),
  unreadPaneIds: {},
  newSessionTarget: null,
  newSectionModalOpen: false,
  renamingTabId: null,
  multilinePaste: null,
  contextMenu: null,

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
    });

    let bootstrap: BootstrapInfo | null = null;
    let shells = DEFAULT_FALLBACK_SHELLS;

    if (tauriPtyTransport.isAvailable()) {
      try {
        bootstrap = await tauriPtyTransport.getBootstrapInfo();
        if (bootstrap.availableShells.length > 0) {
          shells = bootstrap.availableShells;
        }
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
      lastShellId: defaultShell?.id ?? null,
    });
    get().applyPayload(payload);
  },

  applyPayload(payload) {
    for (const closedId of payload.closedPaneIds) {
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

  setTheme(mode) {
    document.documentElement.dataset.theme = mode;
    terminalManager.setThemeMode(mode);
    set({ theme: mode });
  },

  toggleTheme() {
    const next: ThemeMode = get().theme === "dark" ? "light" : "dark";
    get().setTheme(next);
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
    const focusedPaneId =
      target.kind === "tab" ? payload.secondaryId : payload.createdId;
    if (focusedPaneId) {
      requestAnimationFrame(() => terminalManager.focus(focusedPaneId));
    }
  },

  setNewSectionModalOpen(open) {
    set({ newSectionModalOpen: open, contextMenu: null });
  },

  setRenamingTabId(tabId) {
    set({ renamingTabId: tabId });
  },

  setMultilinePaste(prompt) {
    set({ multilinePaste: prompt });
  },

  setContextMenu(menu) {
    set({ contextMenu: menu });
  },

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
}));
