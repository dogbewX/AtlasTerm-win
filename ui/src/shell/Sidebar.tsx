import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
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
import { useSettingsStore } from "../store/settingsStore";
import { createPressHold, type PressHold } from "./pressHold";
import { RENAME_SECTION_EVENT } from "./SectionContextMenu";
import "../styles/sidebar-hold.css";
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

type RowKind = "section" | "layout" | "session" | "pane";
interface RowRef {
  kind: RowKind;
  id: string;
}
const rowKey = (r: RowRef) => `${r.kind}:${r.id}`;

export function Sidebar({ width }: { width?: number }) {
  const defaultFolderMissing = useSettingsStore((s) => s.launch?.default_folder_missing ?? false);
  const session = useSessionStore((s) => s.session);
  const sidebar = useSessionStore((s) => s.sidebar);
  const unreadPaneIds = useSessionStore((s) => s.unreadPaneIds);
  const focusSection = useSessionStore((s) => s.focusSection);
  const setSectionCollapsed = useSessionStore((s) => s.setSectionCollapsed);
  const renameSection = useSessionStore((s) => s.renameSection);
  const renameTab = useSessionStore((s) => s.renameTab);
  const renamePane = useSessionStore((s) => s.renamePane);
  const removeSection = useSessionStore((s) => s.removeSection);
  const selectTab = useSessionStore((s) => s.selectTab);
  const focusPane = useSessionStore((s) => s.focusPane);
  const moveTab = useSessionStore((s) => s.moveTab);
  const openNewSessionPicker = useSessionStore((s) => s.openNewSessionPicker);
  const setNewSectionModalOpen = useSessionStore((s) => s.setNewSectionModalOpen);
  const recentSessions = useSessionStore((s) => s.recentSessions);
  const resumeSession = useSessionStore((s) => s.resumeSession);
  const openSessionsWindow = useSessionStore((s) => s.openSessionsWindow);
  const setSectionContextMenu = useSessionStore((s) => s.setSectionContextMenu);

  const [editing, setEditing] = useState<RowRef | null>(null);
  const [editingName, setEditingName] = useState("");
  const [holdingKey, setHoldingKey] = useState<string | null>(null);
  const [lastClicked, setLastClicked] = useState<RowRef | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; row: RowRef } | null>(null);
  const holdersRef = useRef(new Map<string, PressHold>());
  const startRenameRef = useRef<(row: RowRef) => void>(() => {});
  const [dragOverSectionId, setDragOverSectionId] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  // 1-second tick for live agent elapsed timers in sidebar rows.
  useEffect(() => {
    const id = setInterval(() => setNowMs(Date.now()), 1000);
    return () => clearInterval(id);
  }, []);

  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [menu]);

  useEffect(() => {
    const holders = holdersRef.current;
    return () => {
      for (const h of holders.values()) h.cancel();
    };
  }, []);

  useEffect(() => {
    const onRenameSection = (e: Event) => {
      const id = (e as CustomEvent<string>).detail;
      if (typeof id === "string") startRenameRef.current({ kind: "section", id });
    };
    window.addEventListener(RENAME_SECTION_EVENT, onRenameSection);
    return () => window.removeEventListener(RENAME_SECTION_EVENT, onRenameSection);
  }, []);

  if (!session || !session.sidebarVisible) {
    return null;
  }

  const sectionById = new Map<string, Workspace>();
  for (const ws of session.workspaces) {
    sectionById.set(ws.id, ws);
  }

  const titleForRow = (row: RowRef): string | null => {
    for (const ws of session.workspaces) {
      if (row.kind === "section" && ws.id === row.id) return ws.name;
      for (const tab of ws.tabs) {
        if (row.kind === "layout" && tab.id === row.id) return tabDisplayTitle(tab);
        const panes = collectPanes(tab.layout);
        if (row.kind === "session" && tab.id === row.id) {
          const pane = panes[0];
          return pane ? tab.title?.trim() || paneDisplayTitle(pane) : null;
        }
        if (row.kind === "pane") {
          const pane = panes.find((p) => p.id === row.id);
          if (pane) return paneDisplayTitle(pane);
        }
      }
    }
    return null;
  };

  const startRename = (row: RowRef) => {
    const title = titleForRow(row);
    if (title === null) return;
    setMenu(null);
    setHoldingKey(null);
    setEditing(row);
    setEditingName(title);
  };
  startRenameRef.current = startRename;

  const commitRename = () => {
    const row = editing;
    if (!row) return;
    const trimmed = editingName.trim();
    setEditing(null);
    if (row.kind === "section") {
      if (trimmed) void renameSection(row.id, trimmed);
    } else if (row.kind === "pane") {
      void renamePane(row.id, trimmed);
    } else {
      void renameTab(row.id, trimmed || null);
    }
  };

  const isEditing = (row: RowRef) => editing !== null && rowKey(editing) === rowKey(row);

  const holderFor = (row: RowRef): PressHold => {
    const key = rowKey(row);
    let h = holdersRef.current.get(key);
    if (!h) {
      h = createPressHold({
        onShowProgress: () => setHoldingKey(key),
        onFire: () => startRenameRef.current(row),
        onCancel: () => setHoldingKey((k) => (k === key ? null : k)),
      });
      holdersRef.current.set(key, h);
    }
    return h;
  };

  /** Pointer/click/context-menu props shared by all renamable rows. */
  const rowProps = (row: RowRef, onActivate: () => void) => ({
    onPointerDown: (e: ReactPointerEvent<HTMLElement>) => {
      if (e.button !== 0 || isEditing(row)) return;
      if ((e.target as HTMLElement).closest("button, input")) return;
      holderFor(row).down(e.clientX, e.clientY);
    },
    onPointerMove: (e: ReactPointerEvent<HTMLElement>) =>
      holdersRef.current.get(rowKey(row))?.move(e.clientX, e.clientY),
    onPointerUp: () => holdersRef.current.get(rowKey(row))?.up(),
    onPointerLeave: () => holdersRef.current.get(rowKey(row))?.cancel(),
    onPointerCancel: () => holdersRef.current.get(rowKey(row))?.cancel(),
    onClick: () => {
      if (holdersRef.current.get(rowKey(row))?.consumeClick()) return;
      setLastClicked(row);
      onActivate();
    },
    onContextMenu: (e: React.MouseEvent) => {
      e.preventDefault();
      e.stopPropagation();
      holdersRef.current.get(rowKey(row))?.cancel();
      setLastClicked(row);
      setMenu({ x: e.clientX, y: e.clientY, row });
    },
  });

  const holdClass = (row: RowRef) => (holdingKey === rowKey(row) ? " is-holding" : "");

  const renameInput = (autoFocusLabel: string) => (
    <input
      type="text"
      className="atlas-inline-input"
      value={editingName}
      aria-label={autoFocusLabel}
      autoFocus
      onClick={(e) => e.stopPropagation()}
      onChange={(e) => setEditingName(e.target.value)}
      onBlur={commitRename}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          commitRename();
        } else if (e.key === "Escape") {
          setEditing(null);
        }
      }}
    />
  );

  const renderSection = (section: Workspace, nested = false) => {
    const isFocusedSection = session.focusedWorkspaceId === section.id;
    const totalPanes = section.tabs.reduce(
      (sum, t) => sum + collectPanes(t.layout).length,
      0,
    );
    const isDropTarget = dragOverSectionId === section.id;
    const rollup = sectionAgentRollup(section);
    const blockedCount = sectionBlockedCount(section);
    const sectionRow: RowRef = { kind: "section", id: section.id };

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
          className={`atlas-sb-section-row${isFocusedSection ? " is-focused" : ""}${holdClass(sectionRow)}`}
          {...rowProps(sectionRow, () => void focusSection(section.id))}
          onContextMenu={(e) => {
            e.preventDefault();
            e.stopPropagation();
            holdersRef.current.get(rowKey(sectionRow))?.cancel();
            setLastClicked(sectionRow);
            setMenu(null);
            setSectionContextMenu({ sectionId: section.id, x: e.clientX, y: e.clientY });
          }}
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

          {isEditing(sectionRow) ? (
            renameInput("Rename section")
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
                  const sessionRow: RowRef = { kind: "session", id: tab.id };
                  return (
                    <div
                      key={tab.id}
                      className={`atlas-sb-item${isSelectedTab ? " is-selected" : ""}${holdClass(sessionRow)}`}
                      draggable={!isEditing(sessionRow)}
                      onDragStart={(e) => {
                        holdersRef.current.get(rowKey(sessionRow))?.cancel();
                        e.dataTransfer.setData("application/x-atlasterm-tab", tab.id);
                        e.dataTransfer.setData("application/x-atlasterm-pane", pane.id);
                      }}
                      {...rowProps(sessionRow, () => void focusPane(pane.id))}
                      title={
                        agent
                          ? `${agent.displayName} (${agent.state}) · ${pane.cwd}`
                          : `${pane.shellLabel ?? "Shell"} · ${pane.cwd}`
                      }
                    >
                      <StatusDot status={dotStatus} />
                      {isEditing(sessionRow) ? (
                        renameInput("Rename session")
                      ) : (
                        <span className="atlas-sb-item-title">
                          {tab.title?.trim() || paneDisplayTitle(pane)}
                        </span>
                      )}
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

                const layoutRow: RowRef = { kind: "layout", id: tab.id };
                return (
                  <div key={tab.id} className="atlas-sb-layout-group">
                    <div
                      className={`atlas-sb-item${isSelectedTab ? " is-selected" : ""}${holdClass(layoutRow)}`}
                      draggable={!isEditing(layoutRow)}
                      onDragStart={(e) => {
                        holdersRef.current.get(rowKey(layoutRow))?.cancel();
                        e.dataTransfer.setData("application/x-atlasterm-tab", tab.id);
                      }}
                      {...rowProps(layoutRow, () => void selectTab(tab.id))}
                    >
                      <span className="atlas-sb-kind-icon">
                        <IconLayout4Grid size={12} />
                      </span>
                      {isEditing(layoutRow) ? (
                        renameInput("Rename layout")
                      ) : (
                        <span className="atlas-sb-item-title">
                          {tabDisplayTitle(tab)}
                        </span>
                      )}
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
                            }${holdClass({ kind: "pane", id: cell.pane.id })}`}
                            {...rowProps(
                              { kind: "pane", id: cell.pane.id },
                              () => void focusPane(cell.pane.id),
                            )}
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
                            {isEditing({ kind: "pane", id: cell.pane.id }) ? (
                              renameInput("Rename pane")
                            ) : (
                              <span className="atlas-sb-item-title">
                                {paneDisplayTitle(cell.pane)}
                              </span>
                            )}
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
    <aside
      className="atlas-sidebar"
      style={width ? { width } : undefined}
      tabIndex={-1}
      onKeyDown={(e) => {
        if (e.key !== "Enter" || editing) return;
        const t = e.target as HTMLElement;
        if (t.closest("input, textarea")) return;
        const fallbackId = session.focusedWorkspaceId;
        const row: RowRef | null =
          lastClicked && titleForRow(lastClicked) !== null
            ? lastClicked
            : fallbackId
              ? { kind: "section", id: fallbackId }
              : null;
        if (!row) return;
        e.preventDefault();
        startRename(row);
      }}
    >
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
      {menu && (
        <div
          className="atlas-context-menu"
          style={{ position: "fixed", left: menu.x, top: menu.y }}
          onMouseDown={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            className="atlas-menu-item"
            onClick={() => startRename(menu.row)}
          >
            Rename…
          </button>
        </div>
      )}
      {defaultFolderMissing && (
        <div className="atlas-sidebar-notice" role="status">
          Saved folder is missing; using Home.
        </div>
      )}
    </aside>
  );
}
