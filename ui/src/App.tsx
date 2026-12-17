import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { matchWindowsShortcut } from "./keys/keymap";
import { AboutModal } from "./shell/AboutModal";
import { ClipboardWriteModal } from "./shell/ClipboardWriteModal";
import { DefaultFolderModal } from "./shell/DefaultFolderModal";
import { Inspector } from "./shell/Inspector";
import { IntegrationOfferModal } from "./shell/IntegrationOfferModal";
import { LicenseGateModal } from "./shell/LicenseGateModal";
import { MultilinePasteModal } from "./shell/MultilinePasteModal";
import { NewAgentModal } from "./shell/NewAgentModal";
import { NewSectionModal } from "./shell/NewSectionModal";
import { NewSessionPicker } from "./shell/NewSessionPicker";
import { NewWorktreeModal } from "./shell/NewWorktreeModal";
import { PaneContextMenu } from "./shell/PaneContextMenu";
import { SectionContextMenu } from "./shell/SectionContextMenu";
import { RemoveWorktreeModal } from "./shell/RemoveWorktreeModal";
import { Sidebar } from "./shell/Sidebar";
import { SplitTree } from "./shell/SplitTree";
import { TabBar } from "./shell/TabBar";
import { ToastStack } from "./shell/ToastStack";
import { Toolbar } from "./shell/Toolbar";
import { UpdateBanner } from "./shell/UpdateBanner";
import { UpdateDialog } from "./shell/UpdateDialog";
import {
  getFocusedSection,
  getSelectedTab,
  useSessionStore,
} from "./store/sessionStore";
import { integrationClient } from "./store/SessionClient";
import { useLaunchPhase, useSettingsStore } from "./store/settingsStore";
import { collectPanes } from "./store/sessionTypes";
import { isTauriRuntime } from "./terminal/PtyClient";

const DEFAULT_SIDEBAR_WIDTH = 220;
const MIN_SIDEBAR_WIDTH = 160;
const MAX_SIDEBAR_WIDTH = 480;

const DEFAULT_INSPECTOR_WIDTH = 300;
const MIN_INSPECTOR_WIDTH = 220;
const MAX_INSPECTOR_WIDTH = 520;

function readStoredWidth(key: string, fallback: number, min: number, max: number): number {
  try {
    const raw = window.localStorage.getItem(key);
    if (raw) {
      const parsed = Number(raw);
      if (Number.isFinite(parsed)) {
        return Math.min(max, Math.max(min, Math.round(parsed)));
      }
    }
  } catch {
    // Ignore storage errors.
  }
  return fallback;
}

export function App() {
  const initialized = useSessionStore((s) => s.initialized);
  const session = useSessionStore((s) => s.session);
  const theme = useSessionStore((s) => s.theme);
  const initialize = useSessionStore((s) => s.initialize);
  const openNewSessionPicker = useSessionStore((s) => s.openNewSessionPicker);
  const phase = useLaunchPhase();

  const [sidebarWidth, setSidebarWidth] = useState(() =>
    readStoredWidth(
      "atlas.sidebarWidth",
      DEFAULT_SIDEBAR_WIDTH,
      MIN_SIDEBAR_WIDTH,
      MAX_SIDEBAR_WIDTH,
    ),
  );
  const [inspectorWidth, setInspectorWidth] = useState(() =>
    readStoredWidth(
      "atlas.inspectorWidth",
      DEFAULT_INSPECTOR_WIDTH,
      MIN_INSPECTOR_WIDTH,
      MAX_INSPECTOR_WIDTH,
    ),
  );
  const [draggingEdge, setDraggingEdge] = useState<"sidebar" | "inspector" | null>(null);

  const startResize = (edge: "sidebar" | "inspector", event: React.PointerEvent) => {
    event.preventDefault();
    const startX = event.clientX;
    const initial = edge === "sidebar" ? sidebarWidth : inspectorWidth;
    setDraggingEdge(edge);

    let latest = initial;
    const onMove = (moveEvent: PointerEvent) => {
      const delta = moveEvent.clientX - startX;
      if (edge === "sidebar") {
        latest = Math.min(MAX_SIDEBAR_WIDTH, Math.max(MIN_SIDEBAR_WIDTH, initial + delta));
        setSidebarWidth(latest);
      } else {
        latest = Math.min(MAX_INSPECTOR_WIDTH, Math.max(MIN_INSPECTOR_WIDTH, initial - delta));
        setInspectorWidth(latest);
      }
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      setDraggingEdge(null);
      try {
        window.localStorage.setItem(
          edge === "sidebar" ? "atlas.sidebarWidth" : "atlas.inspectorWidth",
          String(Math.round(latest)),
        );
      } catch {
        // Ignore storage errors.
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);

  // Preferences and the launch gate load before any terminal is created.
  useEffect(() => {
    void useSettingsStore.getState().load({ window: "main" });
  }, []);

  useEffect(() => {
    void initialize();
  }, [initialize]);

  // First-launch integration offer: ask Rust once which agent hooks to offer, only after
  // the EULA gate and the Default Folder prompt have closed.
  useEffect(() => {
    if (!initialized || phase !== "ready") {
      return;
    }
    let cancelled = false;
    integrationClient
      .pendingOffer()
      .then((offer) => {
        if (!cancelled && offer.length > 0) {
          useSessionStore.getState().setIntegrationOffer(offer);
        }
      })
      .catch((error: unknown) => console.warn("integrations: pending offer failed", error));
    return () => {
      cancelled = true;
    };
  }, [initialized, phase]);

  // System Tray menu actions that need the main window's UI.
  useEffect(() => {
    if (!isTauriRuntime()) return;
    const unlisten = listen<{ action: string }>("tray-action", (event) => {
      switch (event.payload.action) {
        case "newAgent":
          useSessionStore.getState().setNewAgentModalOpen(true);
          break;
        case "openSettings":
          void useSettingsStore.getState().openSettings();
          break;
      }
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, []);

  // Global Windows keyboard shortcut router (docs/ARCHITECTURE.md section 4.5).
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const settings = useSettingsStore.getState();
      if (
        !settings.launch ||
        settings.launch.phase !== "ready" ||
        !settings.launch.eula_accepted ||
        settings.aboutOpen ||
        settings.updateDialog ||
        settings.clipboardRequest
      ) {
        return;
      }
      const state = useSessionStore.getState();
      if (
        state.newSessionTarget ||
        state.newSectionModalOpen ||
        state.newAgentModalOpen ||
        state.newWorktreeModal ||
        state.removeWorktreeSectionId ||
        state.multilinePaste ||
        state.integrationOffer
      ) {
        return;
      }

      const action = matchWindowsShortcut(event);
      if (!action) {
        return;
      }

      event.preventDefault();
      event.stopPropagation();

      const section = getFocusedSection(state.session);
      const tab = getSelectedTab(state.session);
      const focusedPaneId =
        tab?.focusedPaneId ?? (tab ? collectPanes(tab.layout)[0]?.id : null);

      switch (action.type) {
        case "newTab":
          state.openNewSessionPicker({
            kind: "tab",
            sectionId: section?.id,
            defaultCwd: section?.root,
          });
          break;
        case "newAgent":
          state.setNewAgentModalOpen(true);
          break;
        case "newWorktree":
          state.openNewWorktreeModal(section?.id);
          break;
        case "focusNextBlocked":
          void state.focusNextBlocked();
          break;
        case "closePane":
          if (focusedPaneId) {
            void state.closePane(focusedPaneId);
          } else if (tab) {
            void state.closeTab(tab.id);
          }
          break;
        case "closeTab":
          if (tab) {
            void state.closeTab(tab.id);
          }
          break;
        case "focusPaneDirection":
          void state.focusPaneDirection(action.direction);
          break;
        case "nextTab":
          void state.selectTabOffset(1);
          break;
        case "prevTab":
          void state.selectTabOffset(-1);
          break;
        case "selectTabIndex":
          void state.selectTabIndex(action.index);
          break;
        case "nextSection":
          void state.focusSectionOffset(1);
          break;
        case "prevSection":
          void state.focusSectionOffset(-1);
          break;
        case "setLayout":
          void state.setLayout(action.shape, action.orientation);
          break;
        case "expandSession":
          void state.expandSession(tab?.id);
          break;
        case "renameTab":
          if (tab) {
            state.setRenamingTabId(tab.id);
          }
          break;
        case "toggleSidebar":
          void state.toggleSidebar();
          break;
        case "toggleInspector":
          void state.toggleInspector();
          break;
        case "showCommands":
          void state.openCommandsTab();
          break;
        case "saveSelectionAsCommand":
          if (focusedPaneId) {
            void state.saveSelectionAsCommand(focusedPaneId);
          }
          break;
        case "openSessionsWindow":
          void state.openSessionsWindow({ tab: "sessions" });
          break;
        case "newSection":
          state.setNewSectionModalOpen(true);
          break;
        case "interrupt":
          if (focusedPaneId) {
            void state.stopPaneProcess(focusedPaneId, "interrupt");
          }
          break;
        case "openSettings":
          void settings.openSettings();
          break;
      }
    };

    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, []);

  const section = getFocusedSection(session);
  const tab = getSelectedTab(session);


  if (phase === "eula") {
    return (
      <div className="atlas-shell atlas-gate-shell">
        <LicenseGateModal />
      </div>
    );
  }

  if (phase === "defaultFolder") {
    return (
      <div className="atlas-shell atlas-gate-shell">
        <DefaultFolderModal />
      </div>
    );
  }

  if (phase === null || !initialized || !session) {
    return (
      <div className="atlas-shell atlas-loading">
        <span>Loading session…</span>
      </div>
    );
  }

  return (
    <div className="atlas-shell">
      <Toolbar />

      <div className="atlas-body">
        {session.sidebarVisible && (
          <>
            <Sidebar width={sidebarWidth} />
            <div
              className={`atlas-panel-resizer${draggingEdge === "sidebar" ? " is-dragging" : ""}`}
              title="Drag to resize sidebar (double-click to reset)"
              onPointerDown={(e) => startResize("sidebar", e)}
              onDoubleClick={() => {
                setSidebarWidth(DEFAULT_SIDEBAR_WIDTH);
                try {
                  window.localStorage.setItem("atlas.sidebarWidth", String(DEFAULT_SIDEBAR_WIDTH));
                } catch {
                  // Ignore storage errors.
                }
              }}
            />
          </>
        )}

        <main className="atlas-main">
          <UpdateBanner />
          <TabBar />
          <div className="atlas-stage">
            {tab ? (
              <SplitTree tab={tab} />
            ) : (
              <div className="atlas-empty-section">
                <div className="atlas-empty-title">
                  {section ? `${section.name} has no open sessions` : "No open sessions"}
                </div>
                <div className="atlas-empty-sub">{section?.root ?? ""}</div>
                <button
                  type="button"
                  className="atlas-btn atlas-btn-primary"
                  onClick={() =>
                    openNewSessionPicker({
                      kind: "tab",
                      sectionId: section?.id,
                      defaultCwd: section?.root,
                    })
                  }
                >
                  New Session (Ctrl+Shift+T)
                </button>
              </div>
            )}
          </div>
        </main>

        {session.inspectorVisible && (
          <>
            <div
              className={`atlas-panel-resizer${draggingEdge === "inspector" ? " is-dragging" : ""}`}
              title="Drag to resize inspector (double-click to reset)"
              onPointerDown={(e) => startResize("inspector", e)}
              onDoubleClick={() => {
                setInspectorWidth(DEFAULT_INSPECTOR_WIDTH);
                try {
                  window.localStorage.setItem("atlas.inspectorWidth", String(DEFAULT_INSPECTOR_WIDTH));
                } catch {
                  // Ignore storage errors.
                }
              }}
            />
            <Inspector width={inspectorWidth} />
          </>
        )}
      </div>

      <footer className="atlas-status-bar">
        <span className="atlas-status-path" title={section?.root}>
          {section ? `${section.name} · ${section.root}` : ""}
        </span>
        <span className="atlas-status-hints">
          New Session: Ctrl+Shift+T · New Agent: Ctrl+Alt+N · Next Blocked: Ctrl+Alt+B
        </span>
      </footer>

      <NewSessionPicker />
      <NewAgentModal />
      <NewWorktreeModal />
      <RemoveWorktreeModal />
      <NewSectionModal />
      <MultilinePasteModal />
      <IntegrationOfferModal />
      <PaneContextMenu />
      <SectionContextMenu />
      <AboutModal />
      <UpdateDialog />
      <ClipboardWriteModal />
      <ToastStack />
    </div>
  );
}
