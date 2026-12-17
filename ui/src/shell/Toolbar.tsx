import {
  IconExpand,
  IconGear,
  IconHistory,
  IconLayout2Cols,
  IconLayout2Stacked,
  IconLayout3Cols,
  IconLayout4Grid,
  IconMoon,
  IconPlus,
  IconSidebarLeft,
  IconSidebarRight,
  IconSparkles,
  IconSun,
} from "../design/AtlasIcons";
import { StatusCapsule } from "../design/AtlasPrimitives";
import { getFocusedSection, getSelectedTab, useSessionStore } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { collectPanes, sessionAgentCounts } from "../store/sessionTypes";

export function Toolbar() {
  const session = useSessionStore((s) => s.session);
  const theme = useSessionStore((s) => s.theme);
  const toggleSidebar = useSessionStore((s) => s.toggleSidebar);
  const toggleInspector = useSessionStore((s) => s.toggleInspector);
  const updateConfig = useSettingsStore((s) => s.updateConfig);
  const openSettings = useSettingsStore((s) => s.openSettings);
  const openNewSessionPicker = useSessionStore((s) => s.openNewSessionPicker);
  const setNewAgentModalOpen = useSessionStore((s) => s.setNewAgentModalOpen);
  const setLayout = useSessionStore((s) => s.setLayout);
  const expandSession = useSessionStore((s) => s.expandSession);
  const focusNextBlocked = useSessionStore((s) => s.focusNextBlocked);
  const openSessionsWindow = useSessionStore((s) => s.openSessionsWindow);

  const section = getFocusedSection(session);
  const tab = getSelectedTab(session);
  const paneCount = tab ? collectPanes(tab.layout).length : 0;
  const canExpand =
    tab !== null &&
    paneCount >= 1 &&
    (tab.gridShape !== null || tab.isGrid || paneCount > 1);

  const activeShape = tab?.gridShape ?? null;
  const activeOrient = tab?.gridOrientation ?? "horizontal";
  const agentCounts = sessionAgentCounts(session);

  return (
    <header className="atlas-toolbar">
      <div className="atlas-toolbar-left">
        <button
          type="button"
          className={`atlas-icon-btn${session?.sidebarVisible ? " is-active" : ""}`}
          onClick={() => void toggleSidebar()}
          title="Toggle Sidebar (Ctrl+Alt+S)"
          aria-label="Toggle Sidebar"
        >
          <IconSidebarLeft />
        </button>

        <button
          type="button"
          className="atlas-icon-btn"
          onClick={() =>
            openNewSessionPicker({
              kind: "tab",
              sectionId: section?.id,
              defaultCwd: section?.root,
            })
          }
          title="New Session (Ctrl+Shift+T)"
          aria-label="New Session"
        >
          <IconPlus />
        </button>

        <button
          type="button"
          className="atlas-icon-btn"
          onClick={() => setNewAgentModalOpen(true)}
          title="New Agent… (Ctrl+Alt+N)"
          aria-label="New Agent"
        >
          <IconSparkles />
        </button>

        <button
          type="button"
          className="atlas-icon-btn"
          onClick={() => void openSessionsWindow({ tab: "sessions" })}
          title="Sessions & Command History (Ctrl+Alt+H)"
          aria-label="Sessions History"
        >
          <IconHistory />
        </button>

        <div className="atlas-control-group" role="group" aria-label="Layout">
          <button
            type="button"
            className={`atlas-seg-btn${
              activeShape === 2 && activeOrient === "horizontal" ? " is-active" : ""
            }`}
            onClick={() => void setLayout(2, "horizontal")}
            title="Layout: 2 sessions (Ctrl+Alt+2)"
            aria-label="Layout: 2 sessions"
          >
            <IconLayout2Cols />
          </button>
          <button
            type="button"
            className={`atlas-seg-btn${
              activeShape === 2 && activeOrient === "vertical" ? " is-active" : ""
            }`}
            onClick={() => void setLayout(2, "vertical")}
            title="Layout: 2 sessions stacked (Ctrl+Alt+Shift+2)"
            aria-label="Layout: 2 sessions stacked"
          >
            <IconLayout2Stacked />
          </button>
          <button
            type="button"
            className={`atlas-seg-btn${activeShape === 3 ? " is-active" : ""}`}
            onClick={() => void setLayout(3, "horizontal")}
            title="Layout: 3 sessions (Ctrl+Alt+3)"
            aria-label="Layout: 3 sessions"
          >
            <IconLayout3Cols />
          </button>
          <button
            type="button"
            className={`atlas-seg-btn${activeShape === 4 ? " is-active" : ""}`}
            onClick={() => void setLayout(4, "horizontal")}
            title="Layout: 4 sessions (Ctrl+Alt+4)"
            aria-label="Layout: 4 sessions"
          >
            <IconLayout4Grid />
          </button>
        </div>

        <button
          type="button"
          className="atlas-icon-btn"
          disabled={!canExpand}
          onClick={() => void expandSession(tab?.id)}
          title="Expand focused session, move the others to tabs (Ctrl+Shift+Enter)"
          aria-label="Expand session"
        >
          <IconExpand />
        </button>
      </div>

      <div className="atlas-toolbar-actions">
        <StatusCapsule
          blocked={agentCounts.blocked}
          done={agentCounts.done}
          onClick={() => void focusNextBlocked()}
        />
        <button
          type="button"
          className="atlas-icon-btn"
          onClick={() => void updateConfig({ appearance: theme === "dark" ? "light" : "dark" })}
          title={theme === "dark" ? "Switch to Atlas Light" : "Switch to Atlas Dark"}
          aria-label="Toggle appearance"
        >
          {theme === "dark" ? <IconSun /> : <IconMoon />}
        </button>
        <button
          type="button"
          className="atlas-icon-btn"
          onClick={() => void openSettings()}
          title="Settings (Ctrl+,)"
          aria-label="Settings"
        >
          <IconGear />
        </button>
        <button
          type="button"
          className={`atlas-icon-btn${session?.inspectorVisible ? " is-active" : ""}`}
          onClick={() => void toggleInspector()}
          title="Toggle Inspector (Ctrl+Alt+I)"
          aria-label="Toggle Inspector"
        >
          <IconSidebarRight />
        </button>
      </div>
    </header>
  );
}
