import { invoke } from "@tauri-apps/api/core";
import { isTauriRuntime } from "../terminal/PtyClient";
import type {
  AgentExplanation,
  AgentManifest,
  Axis,
  Direction,
  GridOrientation,
  SessionStatePayload,
  StopResult,
  StopSignal,
  StopTargets,
} from "./sessionTypes";

function fallbackSessionPayload(): SessionStatePayload {
  const sectionId = "browser-section-1";
  const tabId = "browser-tab-1";
  const paneId = "browser-pane-1";
  return {
    session: {
      v: 2,
      workspaces: [
        {
          id: sectionId,
          name: "Workspace",
          root: "C:\\Workspace",
          repoRoot: null,
          isWorktree: false,
          branch: null,
          tabs: [
            {
              id: tabId,
              title: null,
              layout: {
                type: "pane",
                pane: {
                  id: paneId,
                  cwd: "C:\\Workspace",
                  title: "PowerShell 7",
                  customTitle: null,
                  shell: "pwsh.exe",
                  shellArgs: ["-NoLogo"],
                  shellLabel: "PowerShell 7",
                  agent: null,
                },
              },
              focusedPaneId: paneId,
              zoomedPaneId: null,
              isGrid: false,
              gridShape: null,
              gridOrientation: "horizontal",
            },
          ],
          selectedTabId: tabId,
          collapsedInSidebar: false,
          pinned: true,
        },
      ],
      focusedWorkspaceId: sectionId,
      sidebarVisible: true,
      inspectorVisible: true,
      defaultFolder: "C:\\Workspace",
    },
    sidebar: [{ kind: "section", sectionId }],
    createdId: null,
    secondaryId: null,
    closedPaneIds: [],
  };
}

function callSession<T = SessionStatePayload>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T> {
  if (!isTauriRuntime()) {
    return Promise.resolve(fallbackSessionPayload() as T);
  }
  return invoke<T>(cmd, args);
}

export const sessionClient = {
  get: () => callSession("session_get"),
  createSection: (name: string, defaultFolder?: string) =>
    callSession("session_create_section", {
      name,
      defaultFolder: defaultFolder ?? null,
    }),
  renameSection: (sectionId: string, name: string) =>
    callSession("session_rename_section", { sectionId, name }),
  setSectionFolder: (sectionId: string, folder: string) =>
    callSession("session_set_section_folder", { sectionId, folder }),
  removeSection: (sectionId: string, moveTabsTo?: string | null) =>
    callSession("session_remove_section", {
      sectionId,
      moveTabsTo: moveTabsTo ?? null,
    }),
  focusSection: (sectionId: string) =>
    callSession("session_focus_section", { sectionId }),
  focusSectionOffset: (delta: number) =>
    callSession("session_focus_section_offset", { delta }),
  setSectionCollapsed: (sectionId: string, collapsed: boolean) =>
    callSession("session_set_section_collapsed", { sectionId, collapsed }),

  addTab: (opts: {
    sectionId?: string;
    cwd?: string;
    shellId?: string;
    customTitle?: string;
  }) =>
    callSession("session_add_tab", {
      sectionId: opts.sectionId ?? null,
      cwd: opts.cwd ?? null,
      shellId: opts.shellId ?? null,
      customTitle: opts.customTitle ?? null,
    }),
  closeTab: (tabId: string) => callSession("session_close_tab", { tabId }),
  selectTab: (tabId: string) => callSession("session_select_tab", { tabId }),
  selectTabOffset: (delta: number) =>
    callSession("session_select_tab_offset", { delta }),
  selectTabIndex: (index: number) =>
    callSession("session_select_tab_index", { index }),
  renameTab: (tabId: string, title: string | null) =>
    callSession("session_rename_tab", { tabId, title }),
  moveTab: (tabId: string, targetSectionId: string) =>
    callSession("session_move_tab", { tabId, targetSectionId }),

  splitPane: (opts: {
    paneId: string;
    axis: Axis;
    shellId?: string;
    customTitle?: string;
  }) =>
    callSession("session_split_pane", {
      paneId: opts.paneId,
      axis: opts.axis,
      shellId: opts.shellId ?? null,
      customTitle: opts.customTitle ?? null,
    }),
  closePane: (paneId: string) => callSession("session_close_pane", { paneId }),
  focusPane: (paneId: string) => callSession("session_focus_pane", { paneId }),
  focusPaneDirection: (direction: Direction) =>
    callSession("session_focus_pane_direction", { direction }),
  toggleZoom: (paneId: string) => callSession("session_toggle_zoom", { paneId }),
  setRatio: (splitId: string, ratio: number) =>
    callSession("session_set_ratio", { splitId, ratio }),
  updatePane: (opts: {
    paneId: string;
    title?: string;
    cwd?: string;
    customTitle?: string | null;
  }) =>
    callSession("session_update_pane", {
      paneId: opts.paneId,
      title: opts.title ?? null,
      cwd: opts.cwd ?? null,
      customTitle: opts.customTitle === undefined ? null : opts.customTitle,
    }),

  setLayout: (shape: 2 | 3 | 4, orientation: GridOrientation, sectionId?: string) =>
    callSession("session_set_layout", {
      shape,
      orientation,
      sectionId: sectionId ?? null,
    }),
  fillSlot: (tabId: string, slot: number, paneId: string) =>
    callSession("session_fill_slot", { tabId, slot, paneId }),
  createPaneInSlot: (opts: {
    tabId: string;
    slot: number;
    cwd?: string;
    shellId?: string;
    customTitle?: string;
  }) =>
    callSession("session_create_pane_in_slot", {
      tabId: opts.tabId,
      slot: opts.slot,
      cwd: opts.cwd ?? null,
      shellId: opts.shellId ?? null,
      customTitle: opts.customTitle ?? null,
    }),
  clearSlot: (tabId: string, slot: number) =>
    callSession("session_clear_slot", { tabId, slot }),
  expandSession: (tabId?: string) =>
    callSession("session_expand_session", { tabId: tabId ?? null }),
  arrangeGrid: (paneIds: string[]) =>
    callSession("session_arrange_grid", { paneIds }),

  toggleSidebar: () => callSession("session_toggle_sidebar"),
  toggleInspector: () => callSession("session_toggle_inspector"),
  setWindowTheme: (theme: "dark" | "light"): Promise<void> =>
    isTauriRuntime()
      ? invoke<void>("set_window_theme", { theme })
      : Promise.resolve(),

  // Phase 3: Agent detection & Stop Process
  getManifests: (): Promise<AgentManifest[]> =>
    isTauriRuntime() ? invoke<AgentManifest[]>("agents_manifests") : Promise.resolve([]),
  explainAgent: (paneId: string): Promise<AgentExplanation | null> =>
    isTauriRuntime()
      ? invoke<AgentExplanation | null>("agent_explain", { paneId })
      : Promise.resolve(null),
  markAgentSeen: (paneId: string) =>
    callSession("agent_mark_seen", { paneId }),
  focusNextBlocked: () => callSession("agent_focus_next_blocked"),
  getAgentLaunchCommand: (manifestId: string, shellId?: string): Promise<string> =>
    isTauriRuntime()
      ? invoke<string>("agent_launch_command", {
          manifestId,
          shellId: shellId ?? null,
        })
      : Promise.resolve(manifestId),
  getPaneProcesses: (paneId: string): Promise<StopTargets | null> =>
    isTauriRuntime()
      ? invoke<StopTargets | null>("pane_processes", { paneId })
      : Promise.resolve(null),
  stopPaneProcess: (paneId: string, signal: StopSignal): Promise<StopResult> =>
    invoke<StopResult>("pane_stop_process", { paneId, signal }),
  checkPidsAlive: (pids: number[]): Promise<number[]> =>
    isTauriRuntime()
      ? invoke<number[]>("pane_check_alive", { pids })
      : Promise.resolve([]),
};
