import { invoke } from "@tauri-apps/api/core";
import { isTauriRuntime } from "../terminal/PtyClient";
import type {
  AgentExplanation,
  AgentManifest,
  Axis,
  BootstrapPreview,
  CreateWorktreeRequest,
  CreateWorktreeResponse,
  Direction,
  GitStatus,
  GridOrientation,
  OpenWorktreeResponse,
  PaneCommandsPayload,
  PickSlotTarget,
  ResumeSessionResponse,
  SaveCommandInput,
  SavedCommand,
  SavedCommandScope,
  SelectionToCommandPayload,
  SessionQuery,
  SessionRecord,
  SessionStatePayload,
  SessionsWindowParams,
  RankedCommand,
  RemoveWorktreeResponse,
  ShellCommandWithSession,
  StopResult,
  StopSignal,
  StopTargets,
  WorktreeInfo,
} from "./sessionTypes";
import type {
  AtlasPathStatus,
  IntegrationActionResult,
  IntegrationStatus,
} from "./integrationTypes";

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

const WORKTREE_UNAVAILABLE = "unsupported: worktrees need the desktop app";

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

  // Phase 4: SQLite Registry, Command Log & Saved Commands
  getPaneCommands: (
    paneId: string,
    opts?: { limit?: number; matching?: string },
  ): Promise<PaneCommandsPayload> =>
    isTauriRuntime()
      ? invoke<PaneCommandsPayload>("commands_for_pane", {
          paneId,
          limit: opts?.limit ?? null,
          matching: opts?.matching ?? null,
        })
      : Promise.resolve({
          sessionId: null,
          loggingDisabled: false,
          commands: [],
          recentUnique: [],
          savedSourceIds: [],
        }),
  searchCommands: (
    text: string,
    limit?: number,
    sessionId?: string | null,
  ): Promise<ShellCommandWithSession[]> =>
    isTauriRuntime()
      ? invoke<ShellCommandWithSession[]>("commands_search", {
          text,
          limit: limit ?? null,
          sessionId: sessionId ?? null,
        })
      : Promise.resolve([]),
  rankedCommands: (opts?: {
    limit?: number;
    matching?: string;
  }): Promise<RankedCommand[]> =>
    isTauriRuntime()
      ? invoke<RankedCommand[]>("registry_ranked_commands", {
          limit: opts?.limit ?? null,
          matching: opts?.matching ?? null,
        })
      : Promise.resolve([]),
  listSavedCommands: (opts: {
    paneId?: string | null;
    sectionId?: string | null;
    agentKind?: string | null;
  }): Promise<SavedCommand[]> =>
    isTauriRuntime()
      ? invoke<SavedCommand[]>("saved_commands_list", {
          paneId: opts.paneId ?? null,
          sectionId: opts.sectionId ?? null,
          agentKind: opts.agentKind ?? null,
        })
      : Promise.resolve([]),
  saveCommand: (input: SaveCommandInput): Promise<SavedCommand> =>
    invoke<SavedCommand>("saved_command_save", { input }),
  deleteSavedCommand: (id: string): Promise<boolean> =>
    invoke<boolean>("saved_command_delete", { id }),
  deleteSavedCommandBySource: (sourceCommandId: number): Promise<number> =>
    invoke<number>("saved_command_delete_by_source", { sourceCommandId }),
  moveSavedCommand: (
    id: string,
    scope: SavedCommandScope,
    owner: string | null,
  ): Promise<SavedCommand | null> =>
    invoke<SavedCommand | null>("saved_command_move", { id, scope, owner }),
  reorderSavedCommands: (ids: string[]): Promise<void> =>
    invoke<void>("saved_command_reorder", { ids }),
  runSavedCommand: (paneId: string, text: string, enter: boolean): Promise<void> =>
    invoke<void>("saved_command_run", { paneId, text, enter }),
  selectionToCommand: (selection: string): Promise<SelectionToCommandPayload> =>
    isTauriRuntime()
      ? invoke<SelectionToCommandPayload>("selection_to_command", { selection })
      : Promise.resolve({
          text: selection.trim(),
          defaultName: selection.trim().slice(0, 32),
        }),
  setSectionLoggingDisabled: (sectionId: string, disabled: boolean) =>
    callSession("session_set_section_logging_disabled", { sectionId, disabled }),
  listRegistrySessions: (query?: SessionQuery): Promise<SessionRecord[]> =>
    isTauriRuntime()
      ? invoke<SessionRecord[]>("registry_list_sessions", { query: query ?? null })
      : Promise.resolve([]),
  recentRegistrySessions: (limit?: number): Promise<SessionRecord[]> =>
    isTauriRuntime()
      ? invoke<SessionRecord[]>("registry_recent_sessions", { limit: limit ?? 5 })
      : Promise.resolve([]),
  getPaneRegistrySession: (paneId: string): Promise<SessionRecord | null> =>
    isTauriRuntime()
      ? invoke<SessionRecord | null>("registry_pane_session", { paneId })
      : Promise.resolve(null),
  renameRegistrySession: (id: string, title: string): Promise<SessionRecord | null> =>
    invoke<SessionRecord | null>("registry_rename_session", { id, title }),
  relocateRegistrySession: (id: string, root: string): Promise<SessionRecord | null> =>
    invoke<SessionRecord | null>("registry_relocate_session", { id, root }),
  forgetRegistrySession: (id: string): Promise<boolean> =>
    invoke<boolean>("registry_forget_session", { id }),
  resumeRegistrySession: (
    id: string,
    pickTarget?: PickSlotTarget | null,
  ): Promise<ResumeSessionResponse> =>
    invoke<ResumeSessionResponse>("registry_resume_session", {
      id,
      pickTarget: pickTarget ?? null,
    }),
  openSessionsWindow: (params?: SessionsWindowParams): Promise<void> =>
    isTauriRuntime()
      ? invoke<void>("open_sessions_window", { params: params ?? null })
      : Promise.resolve(),

  // Managed git worktrees (spec 06)
  worktreeStatus: (path: string): Promise<GitStatus | null> =>
    isTauriRuntime()
      ? invoke<GitStatus | null>("worktree_status", { path })
      : Promise.resolve(null),
  worktreeList: (repo: string): Promise<WorktreeInfo[]> =>
    isTauriRuntime() ? invoke<WorktreeInfo[]>("worktree_list", { repo }) : Promise.resolve([]),
  worktreeBootstrapPreview: (
    repo: string,
    branch: string,
    location?: string | null,
  ): Promise<BootstrapPreview | null> =>
    isTauriRuntime()
      ? invoke<BootstrapPreview>("worktree_bootstrap_preview", {
          repo,
          branch,
          location: location ?? null,
        })
      : Promise.resolve(null),
  worktreeCreate: (request: CreateWorktreeRequest): Promise<CreateWorktreeResponse> =>
    isTauriRuntime()
      ? invoke<CreateWorktreeResponse>("worktree_create", { request })
      : Promise.reject(new Error(WORKTREE_UNAVAILABLE)),
  worktreeOpen: (path: string, label?: string | null): Promise<OpenWorktreeResponse> =>
    isTauriRuntime()
      ? invoke<OpenWorktreeResponse>("worktree_open", { path, label: label ?? null })
      : Promise.reject(new Error(WORKTREE_UNAVAILABLE)),
  worktreeRemove: (target: {
    path?: string | null;
    sectionId?: string | null;
    force: boolean;
  }): Promise<RemoveWorktreeResponse> =>
    isTauriRuntime()
      ? invoke<RemoveWorktreeResponse>("worktree_remove", {
          path: target.path ?? null,
          sectionId: target.sectionId ?? null,
          force: target.force,
        })
      : Promise.reject(new Error(WORKTREE_UNAVAILABLE)),
  worktreeReveal: (path: string): Promise<void> =>
    isTauriRuntime() ? invoke<void>("worktree_reveal", { path }) : Promise.resolve(),
  worktreeRerunSetup: (sectionId: string): Promise<void> =>
    isTauriRuntime()
      ? invoke<void>("worktree_rerun_setup", { sectionId })
      : Promise.reject(new Error(WORKTREE_UNAVAILABLE)),
};

export const integrationClient = {
  status: (): Promise<IntegrationStatus[]> =>
    isTauriRuntime() ? invoke<IntegrationStatus[]>("integrations_status") : Promise.resolve([]),
  pendingOffer: (): Promise<IntegrationStatus[]> =>
    isTauriRuntime()
      ? invoke<IntegrationStatus[]>("integrations_pending_offer")
      : Promise.resolve([]),
  install: (kinds: string[]): Promise<IntegrationActionResult[]> =>
    isTauriRuntime()
      ? invoke<IntegrationActionResult[]>("integrations_install", { kinds })
      : Promise.resolve([]),
  uninstall: (kind: string, restoreBackup: boolean): Promise<IntegrationActionResult> =>
    isTauriRuntime()
      ? invoke<IntegrationActionResult>("integrations_uninstall", { kind, restoreBackup })
      : Promise.resolve({ kind, ok: true, message: "" }),
  pathStatus: (): Promise<AtlasPathStatus | null> =>
    isTauriRuntime() ? invoke<AtlasPathStatus>("atlas_path_status") : Promise.resolve(null),
  pathInstall: (): Promise<AtlasPathStatus | null> =>
    isTauriRuntime() ? invoke<AtlasPathStatus>("atlas_path_install") : Promise.resolve(null),
  markOffered: (kinds: string[]): Promise<void> =>
    isTauriRuntime()
      ? invoke<void>("integrations_mark_offered", { kinds })
      : Promise.resolve(),
};
