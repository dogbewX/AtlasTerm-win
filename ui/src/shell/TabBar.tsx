import { useEffect, useState } from "react";
import { IconClose, IconPlus } from "../design/AtlasIcons";
import { StatusDot } from "../design/AtlasPrimitives";
import { getFocusedSection, useSessionStore } from "../store/sessionStore";
import {
  collectPanes,
  tabAgentRollup,
  tabDisplayTitle,
  type Tab,
} from "../store/sessionTypes";

export function TabBar() {
  const session = useSessionStore((s) => s.session);
  const unreadPaneIds = useSessionStore((s) => s.unreadPaneIds);
  const renamingTabId = useSessionStore((s) => s.renamingTabId);
  const setRenamingTabId = useSessionStore((s) => s.setRenamingTabId);
  const selectTab = useSessionStore((s) => s.selectTab);
  const closeTab = useSessionStore((s) => s.closeTab);
  const renameTab = useSessionStore((s) => s.renameTab);
  const openNewSessionPicker = useSessionStore((s) => s.openNewSessionPicker);

  const [draftTitle, setDraftTitle] = useState("");
  const section = getFocusedSection(session);

  useEffect(() => {
    if (!renamingTabId || !section) {
      return;
    }
    const target = section.tabs.find((t) => t.id === renamingTabId);
    if (target) {
      setDraftTitle(target.title ?? tabDisplayTitle(target));
    }
  }, [renamingTabId, section]);

  if (!section) {
    return null;
  }

  const commitRename = (tabId: string) => {
    setRenamingTabId(null);
    const trimmed = draftTitle.trim();
    void renameTab(tabId, trimmed.length > 0 ? trimmed : null);
  };

  const tabHasUnread = (tab: Tab): boolean =>
    collectPanes(tab.layout).some((p) => Boolean(unreadPaneIds[p.id]));

  return (
    <div className="atlas-tabbar" role="tablist">
      <div
        className="atlas-tabs-scroll"
        onWheel={(e) => {
          if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
            e.currentTarget.scrollLeft += e.deltaY;
          }
        }}
      >
        {section.tabs.map((tab) => {
          const selected = section.selectedTabId === tab.id;
          const panes = collectPanes(tab.layout);
          const singlePane =
            panes.length === 1 && tab.gridShape === null && !tab.isGrid
              ? panes[0]
              : null;
          const unread = !selected && tabHasUnread(tab);
          const rollup = tabAgentRollup(tab);

          return (
            <div
              key={tab.id}
              role="tab"
              aria-selected={selected}
              className={`atlas-tab${selected ? " is-selected" : ""}`}
              draggable={singlePane !== null}
              onDragStart={(e) => {
                if (singlePane) {
                  e.dataTransfer.setData("application/x-atlasterm-tab", tab.id);
                  e.dataTransfer.setData("application/x-atlasterm-pane", singlePane.id);
                }
              }}
              onClick={() => void selectTab(tab.id)}
              onDoubleClick={() => {
                setDraftTitle(tab.title ?? tabDisplayTitle(tab));
                setRenamingTabId(tab.id);
              }}
            >
              {unread && <span className="atlas-tab-unread" title="Unread output" />}
              {rollup && <StatusDot status={rollup} />}
              {renamingTabId === tab.id ? (
                <input
                  type="text"
                  className="atlas-inline-input atlas-tab-input"
                  value={draftTitle}
                  autoFocus
                  onClick={(e) => e.stopPropagation()}
                  onChange={(e) => setDraftTitle(e.target.value)}
                  onBlur={() => commitRename(tab.id)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") commitRename(tab.id);
                    if (e.key === "Escape") setRenamingTabId(null);
                  }}
                />
              ) : (
                <span className="atlas-tab-title">{tabDisplayTitle(tab)}</span>
              )}
              <button
                type="button"
                className="atlas-tab-close"
                aria-label="Close Tab"
                title="Close Tab"
                onClick={(e) => {
                  e.stopPropagation();
                  void closeTab(tab.id);
                }}
              >
                <IconClose size={10} />
              </button>
            </div>
          );
        })}
      </div>

      <button
        type="button"
        className="atlas-tab-add"
        title="New Session (Ctrl+Shift+T)"
        aria-label="New Session"
        onClick={() =>
          openNewSessionPicker({
            kind: "tab",
            sectionId: section.id,
            defaultCwd: section.root,
          })
        }
      >
        <IconPlus size={12} />
      </button>
    </div>
  );
}
