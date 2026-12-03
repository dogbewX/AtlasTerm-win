import { useEffect, useState } from "react";
import {
  IconBranch,
  IconChevronRight,
  IconClose,
  IconFolder,
  IconLayout4Grid,
  IconPlus,
  IconTerminal,
} from "../design/AtlasIcons";
import { CollapsibleSection, StatusDot } from "../design/AtlasPrimitives";
import { useSessionStore } from "../store/sessionStore";
import {
  collectCells,
  collectPanes,
  formatElapsed,
  formatRelativeTime,
  paneDisplayTitle,
  pathLeaf,
  sectionAgentRollup,
  sectionBlockedCount,
  sessionRecordDisplayTitle,
  tabDisplayTitle,
  type Workspace,
} from "../store/sessionTypes";

export function Sidebar({ width }: { width?: number }) {
  const session = useSessionStore((s) => s.session);
  const sidebar = useSessionStore((s) => s.sidebar);
  const unreadPaneIds = useSessionStore((s) => s.unreadPaneIds);
  const focusSection = useSessionStore((s) => s.focusSection);
  const setSectionCollapsed = useSessionStore((s) => s.setSectionCollapsed);
  const renameSection = useSessionStore((s) => s.renameSection);
  const removeSection = useSessionStore((s) => s.removeSection);
  const selectTab = useSessionStore((s) => s.selectTab);
  const focusPane = useSessionStore((s) => s.focusPane);
  const moveTab = useSessionStore((s) => s.moveTab);
  const openNewSessionPicker = useSessionStore((s) => s.openNewSessionPicker);
  const setNewSectionModalOpen = useSessionStore((s) => s.setNewSectionModalOpen);
  const recentSessions = useSessionStore((s) => s.recentSessions);
  const resumeSession = useSessionStore((s) => s.resumeSession);
  const openSessionsWindow = useSessionStore((s) => s.openSessionsWindow);

  const [editingSectionId, setEditingSectionId] = useState<string | null>(null);
  const [editingName, setEditingName] = useState("");
  const [dragOverSectionId, setDragOverSectionId] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  // 1-second tick for live agent elapsed timers in sidebar rows.
  useEffect(() => {
    const id = setInterval(() => setNowMs(Date.now()), 1000);
    return () => clearInterval(id);
  }, []);

  if (!session || !session.sidebarVisible) {
    return null;
  }

  const sectionById = new Map<string, Workspace>();
  for (const ws of session.workspaces) {
    sectionById.set(ws.id, ws);
  }

  const startRename = (section: Workspace) => {
    setEditingSectionId(section.id);
    setEditingName(section.name);
  };

  const commitRename = (sectionId: string) => {
    const trimmed = editingName.trim();
    setEditingSectionId(null);
    if (trimmed) {
      void renameSection(sectionId, trimmed);
    }
  };

  const renderSection = (section: Workspace, nested = false) => {
    const isFocusedSection = session.focusedWorkspaceId === section.id;
    const totalPanes = section.tabs.reduce(
      (sum, t) => sum + collectPanes(t.layout).length,
      0,
    );
    const isDropTarget = dragOverSectionId === section.id;
    const rollup = sectionAgentRollup(section);
    const blockedCount = sectionBlockedCount(section);

    return (
      <div
        key={section.id}
        className={`atlas-sb-section${nested ? " is-nested" : ""}${
          isDropTarget ? " is-drop-target" : ""
        }`}
        onDragOver={(e) => {
          if (e.dataTransfer.types.includes("application/x-atlasterm-tab")) {
            e.preventDefault();
            setDragOverSectionId(section.id);
          }
        }}
        onDragLeave={() => {
          if (dragOverSectionId === section.id) {
            setDragOverSectionId(null);
          }
        }}
        onDrop={(e) => {
          e.preventDefault();
          setDragOverSectionId(null);
          const tabId = e.dataTransfer.getData("application/x-atlasterm-tab");
          if (tabId) {
            void moveTab(tabId, section.id);
          }
        }}
      >
        <div
          className={`atlas-sb-section-row${isFocusedSection ? " is-focused" : ""}`}
          onClick={() => void focusSection(section.id)}
          onDoubleClick={() => startRename(section)}
        >
          <button
            type="button"
            className="atlas-sb-chevron"
            onClick={(e) => {
              e.stopPropagation();
              void setSectionCollapsed(section.id, !section.collapsedInSidebar);
            }}
            aria-label={section.collapsedInSidebar ? "Expand section" : "Collapse section"}
          >
            <span className={`atlas-chevron-wrap${section.collapsedInSidebar ? "" : " is-open"}`}>
              <IconChevronRight size={9} />
            </span>
          </button>

          {rollup && <StatusDot status={rollup} />}

          <span className="atlas-sb-kind-icon">
            {section.isWorktree ? <IconBranch size={12} /> : <IconFolder size={12} />}
          </span>

          {editingSectionId === section.id ? (
            <input
              type="text"
              className="atlas-inline-input"
              value={editingName}
              autoFocus
              onClick={(e) => e.stopPropagation()}
              onChange={(e) => setEditingName(e.target.value)}
              onBlur={() => commitRename(section.id)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  commitRename(section.id);
                } else if (e.key === "Escape") {
                  setEditingSectionId(null);
                }
              }}
            />
          ) : (
            <span className="atlas-sb-section-name" title={section.root}>
              {section.name}
            </span>
          )}

          {blockedCount > 0 && (
            <span className="atlas-sb-blocked-badge" title={`${blockedCount} blocked`}>
              ● {blockedCount}
            </span>
          )}

          <span className="atlas-sb-row-hover-actions">
            <button
              type="button"
              className="atlas-sb-mini-btn"
              title={`New session in ${section.name}`}
              aria-label={`New session in ${section.name}`}
              onClick={(e) => {
                e.stopPropagation();
                openNewSessionPicker({
                  kind: "tab",
                  sectionId: section.id,
                  defaultCwd: section.root,
                });
              }}
            >
              <IconPlus size={11} />
            </button>
            {session.workspaces.length > 1 && (
              <button
                type="button"
                className="atlas-sb-mini-btn"
                title={`Remove section ${section.name}`}
                aria-label={`Remove section ${section.name}`}
                onClick={(e) => {
                  e.stopPropagation();
                  const fallbackTarget = session.workspaces.find(
                    (w) => w.id !== section.id,
                  )?.id;
                  void removeSection(
                    section.id,
                    totalPanes > 0 ? fallbackTarget : null,
                  );
                }}
              >
                <IconClose size={10} />
              </button>
            )}
          </span>

          <span className="atlas-sb-count">{totalPanes}</span>
        </div>

        {!section.collapsedInSidebar && (
          <div className="atlas-sb-children">
            {section.tabs.length === 0 ? (
              <button
                type="button"
                className="atlas-sb-empty-action"
                onClick={() =>
                  openNewSessionPicker({
                    kind: "tab",
                    sectionId: section.id,
                    defaultCwd: section.root,
                  })
                }
              >
                New Session
              </button>
            ) : (
              section.tabs.map((tab) => {
                const isSelectedTab =
                  isFocusedSection && section.selectedTabId === tab.id;
                const isLayout =
                  tab.gridShape !== null ||
                  tab.isGrid ||
                  collectPanes(tab.layout).length > 1;
                const cells = collectCells(tab.layout);

                if (!isLayout) {
                  const pane = collectPanes(tab.layout)[0];
                  if (!pane) return null;
                  const unread = Boolean(unreadPaneIds[pane.id]);
                  const agent = pane.agent;
                  const dotStatus = agent
                    ? agent.state
                    : unread
                      ? "working"
                      : "idle";
                  return (
                    <div
                      key={tab.id}
                      className={`atlas-sb-item${isSelectedTab ? " is-selected" : ""}`}
                      draggable
                      onDragStart={(e) => {
                        e.dataTransfer.setData("application/x-atlasterm-tab", tab.id);
                        e.dataTransfer.setData("application/x-atlasterm-pane", pane.id);
                      }}
                      onClick={() => void focusPane(pane.id)}
                      title={
                        agent
                          ? `${agent.displayName} (${agent.state}) · ${pane.cwd}`
                          : `${pane.shellLabel ?? "Shell"} · ${pane.cwd}`
                      }
                    >
                      <StatusDot status={dotStatus} />
                      <span className="atlas-sb-item-title">
                        {tab.title?.trim() || paneDisplayTitle(pane)}
                      </span>
                      {agent ? (
                        <span
                          className={`atlas-elapsed is-${agent.state}`}
                          aria-label={agent.state}
                        >
                          {formatElapsed(agent.sinceEpochMs, nowMs)}
                        </span>
                      ) : (
                        <span className="atlas-sb-item-meta">
                          {pathLeaf(pane.cwd)}
                        </span>
                      )}
                    </div>
                  );
                }

                return (
                  <div key={tab.id} className="atlas-sb-layout-group">
                    <div
                      className={`atlas-sb-item${isSelectedTab ? " is-selected" : ""}`}
                      draggable
                      onDragStart={(e) => {
                        e.dataTransfer.setData("application/x-atlasterm-tab", tab.id);
                      }}
                      onClick={() => void selectTab(tab.id)}
                    >
                      <span className="atlas-sb-kind-icon">
                        <IconLayout4Grid size={12} />
                      </span>
                      <span className="atlas-sb-item-title">
                        {tabDisplayTitle(tab)}
                      </span>
                    </div>
                    <div className="atlas-sb-slot-list">
                      {cells.map((cell, idx) =>
                        cell.kind === "empty" ? (
                          <div key={cell.id} className="atlas-sb-slot-empty">
                            empty slot
                          </div>
                        ) : (
                          <div
                            key={cell.pane.id}
                            className={`atlas-sb-slot-pane${
                              isSelectedTab && tab.focusedPaneId === cell.pane.id
                                ? " is-focused"
                                : ""
                            }`}
                            onClick={() => void focusPane(cell.pane.id)}
                            title={
                              cell.pane.agent
                                ? `${cell.pane.agent.displayName} (${cell.pane.agent.state}) · slot ${idx + 1}`
                                : `${cell.pane.shellLabel ?? "Shell"} · ${cell.pane.cwd} · slot ${idx + 1}`
                            }
                          >
                            <StatusDot
                              status={
                                cell.pane.agent
                                  ? cell.pane.agent.state
                                  : unreadPaneIds[cell.pane.id]
                                    ? "working"
                                    : "idle"
                              }
                            />
                            <span className="atlas-sb-item-title">
                              {paneDisplayTitle(cell.pane)}
                            </span>
                            {cell.pane.agent && (
                              <span
                                className={`atlas-elapsed is-${cell.pane.agent.state}`}
                              >
                                {formatElapsed(cell.pane.agent.sinceEpochMs, nowMs)}
                              </span>
                            )}
                          </div>
                        ),
                      )}
                    </div>
                  </div>
                );
              })
            )}
          </div>
        )}
      </div>
    );
  };

  return (
    <aside className="atlas-sidebar" style={width ? { width } : undefined}>
      <div className="atlas-sb-scroll">
        <CollapsibleSection
          title="SECTIONS"
          storageKey="sidebar.section.workspaces"
          accessory={
            <button
              type="button"
              className="atlas-sb-mini-btn"
              title="New Section… (Ctrl+Shift+N)"
              aria-label="New Section"
              onClick={() => setNewSectionModalOpen(true)}
            >
              <IconPlus size={11} />
            </button>
          }
        >
          {sidebar.map((entry) => {
            if (entry.kind === "section") {
              const ws = sectionById.get(entry.sectionId);
              return ws ? renderSection(ws, false) : null;
            }
            return (
              <div key={entry.repoRoot} className="atlas-sb-repo-group">
                <div className="atlas-sb-repo-title" title={entry.repoRoot}>
                  {entry.name}
                </div>
                {entry.sectionIds.map((id) => {
                  const ws = sectionById.get(id);
                  return ws ? renderSection(ws, true) : null;
                })}
              </div>
            );
          })}
        </CollapsibleSection>

        {recentSessions.length > 0 && (
          <div className="atlas-sb-recent">
            <CollapsibleSection
              title="RECENT"
              storageKey="sidebar.section.recent"
              defaultExpanded={false}
              accessory={
                <button
                  type="button"
                  className="atlas-link-btn"
                  onClick={() => void openSessionsWindow({ tab: "sessions" })}
                >
                  Show all…
                </button>
              }
            >
              <div className="atlas-sb-recent-list">
                {recentSessions.map((rec) => (
                  <div
                    key={rec.id}
                    className="atlas-sb-item"
                    title={`Resume ${sessionRecordDisplayTitle(rec)} in ${rec.cwd}`}
                    onClick={() => void resumeSession(rec.id)}
                  >
                    {rec.agentKind === "shell" ? (
                      <span className="atlas-sb-kind-icon">
                        <IconTerminal size={11} />
                      </span>
                    ) : (
                      <StatusDot status={rec.lastState} />
                    )}
                    <span className="atlas-sb-item-title">
                      {sessionRecordDisplayTitle(rec)}
                    </span>
                    <span className="atlas-sb-item-meta">
                      {formatRelativeTime(rec.lastActiveAt, nowMs)}
                    </span>
                  </div>
                ))}
              </div>
            </CollapsibleSection>
          </div>
        )}
      </div>
    </aside>
  );
}
