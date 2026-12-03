import { useEffect } from "react";
import { matchWindowsShortcut } from "./keys/keymap";
import { Inspector } from "./shell/Inspector";
import { MultilinePasteModal } from "./shell/MultilinePasteModal";
import { NewSectionModal } from "./shell/NewSectionModal";
import { NewSessionPicker } from "./shell/NewSessionPicker";
import { PaneContextMenu } from "./shell/PaneContextMenu";
import { Sidebar } from "./shell/Sidebar";
import { SplitTree } from "./shell/SplitTree";
import { TabBar } from "./shell/TabBar";
import { Toolbar } from "./shell/Toolbar";
import {
  getFocusedSection,
  getSelectedTab,
  useSessionStore,
} from "./store/sessionStore";
import { collectPanes, tabDisplayTitle } from "./store/sessionTypes";
import { terminalManager } from "./terminal/TerminalManager";

export function App() {
  const initialized = useSessionStore((s) => s.initialized);
  const session = useSessionStore((s) => s.session);
  const theme = useSessionStore((s) => s.theme);
  const initialize = useSessionStore((s) => s.initialize);
  const openNewSessionPicker = useSessionStore((s) => s.openNewSessionPicker);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);

  useEffect(() => {
    void initialize();
  }, [initialize]);

  // Global Windows keyboard shortcut router (docs/ARCHITECTURE.md section 4.5).
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const state = useSessionStore.getState();
      if (
        state.newSessionTarget ||
        state.newSectionModalOpen ||
        state.multilinePaste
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
        case "newSection":
          state.setNewSectionModalOpen(true);
          break;
        case "interrupt":
          if (focusedPaneId) {
            terminalManager.sendInterrupt(focusedPaneId);
          }
          break;
      }
    };

    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, []);

  const section = getFocusedSection(session);
  const tab = getSelectedTab(session);

  useEffect(() => {
    const label = tab ? tabDisplayTitle(tab) : section?.name ?? "AtlasTerm";
    document.title = `AtlasTerm — ${label}`;
  }, [tab, section]);

  if (!initialized || !session) {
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
        <Sidebar />

        <main className="atlas-main">
          <TabBar />
          <div className="atlas-stage">
            {tab ? (
              <SplitTree tab={tab} />
            ) : (
              <div className="atlas-empty-section">
                <div className="atlas-empty-title">
                  {section ? `${section.name} has no open sessions` : "No open sessions"}
                </div>
                <div className="atlas-empty-sub">
                  {section?.root ?? ""}
                </div>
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
                  New Terminal Session (Ctrl+Shift+T)
                </button>
              </div>
            )}
          </div>
        </main>

        <Inspector />
      </div>

      <footer className="atlas-status-bar">
        <span className="atlas-status-path" title={section?.root}>
          {section ? `${section.name} · ${section.root}` : ""}
        </span>
        <span className="atlas-status-hints">
          New Session: Ctrl+Shift+T · Layouts: Ctrl+Alt+2/3/4 · Copy/Paste: Ctrl+Shift+C/V
        </span>
      </footer>

      <NewSessionPicker />
      <NewSectionModal />
      <MultilinePasteModal />
      <PaneContextMenu />
    </div>
  );
}
