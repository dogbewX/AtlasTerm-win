import { useEffect, useRef, useState } from "react";
import { TerminalPane } from "../components/TerminalPane";
import { IconClose, IconMoveToTab } from "../design/AtlasIcons";
import { StatusDot } from "../design/AtlasPrimitives";
import { getFocusedSection, useSessionStore } from "../store/sessionStore";
import {
  collectCells,
  collectPanes,
  findPaneInNode,
  formatElapsed,
  paneDisplayTitle,
  pathLeaf,
  type Pane,
  type SplitNode,
  type Tab,
} from "../store/sessionTypes";
import { terminalManager, type PaneRuntimeState } from "../terminal/TerminalManager";

export interface SplitTreeProps {
  tab: Tab;
}

export function SplitTree({ tab }: SplitTreeProps) {
  const session = useSessionStore((s) => s.session);
  const arrangeGrid = useSessionStore((s) => s.arrangeGrid);
  const [dropHighlightSingle, setDropHighlightSingle] = useState(false);

  const section = getFocusedSection(session);
  const totalPanes = collectPanes(tab.layout).length;
  const isGrid = tab.isGrid || tab.gridShape !== null;
  const showPaneHeader = isGrid || totalPanes > 1;

  const slotByCellId = new Map<string, number>();
  collectCells(tab.layout).forEach((cell, idx) => {
    slotByCellId.set(cell.kind === "pane" ? cell.pane.id : cell.id, idx);
  });

  const candidatePanes: Pane[] = [];
  if (section) {
    for (const otherTab of section.tabs) {
      if (otherTab.id === tab.id) continue;
      candidatePanes.push(...collectPanes(otherTab.layout));
    }
  }

  if (tab.zoomedPaneId) {
    const zoomed = findPaneInNode(tab.layout, tab.zoomedPaneId);
    if (zoomed) {
      return (
        <div className="atlas-split-root">
          <PaneContainer
            pane={zoomed}
            tab={tab}
            focused={true}
            showHeader={true}
            slotIndex={slotByCellId.get(zoomed.id) ?? null}
          />
        </div>
      );
    }
  }

  const singlePane =
    !isGrid && totalPanes === 1 ? collectPanes(tab.layout)[0] : null;

  return (
    <div
      className={`atlas-split-root${dropHighlightSingle ? " is-drop-target" : ""}`}
      onDragOver={(e) => {
        if (
          singlePane &&
          e.dataTransfer.types.includes("application/x-atlasterm-pane")
        ) {
          e.preventDefault();
          setDropHighlightSingle(true);
        }
      }}
      onDragLeave={() => setDropHighlightSingle(false)}
      onDrop={(e) => {
        setDropHighlightSingle(false);
        if (!singlePane) return;
        const draggedPaneId = e.dataTransfer.getData("application/x-atlasterm-pane");
        if (draggedPaneId && draggedPaneId !== singlePane.id) {
          e.preventDefault();
          void arrangeGrid([singlePane.id, draggedPaneId]);
        }
      }}
    >
      <SplitNodeView
        node={tab.layout}
        tab={tab}
        isGrid={isGrid}
        showPaneHeader={showPaneHeader}
        slotByCellId={slotByCellId}
        candidatePanes={candidatePanes}
      />
    </div>
  );
}

interface SplitNodeViewProps {
  node: SplitNode;
  tab: Tab;
  isGrid: boolean;
  showPaneHeader: boolean;
  slotByCellId: Map<string, number>;
  candidatePanes: Pane[];
}

function SplitNodeView({
  node,
  tab,
  isGrid,
  showPaneHeader,
  slotByCellId,
  candidatePanes,
}: SplitNodeViewProps) {
  const setRatio = useSessionStore((s) => s.setRatio);
  const splitRef = useRef<HTMLDivElement | null>(null);
  const [liveRatio, setLiveRatio] = useState<number | null>(null);

  if (node.type === "pane") {
    return (
      <PaneContainer
        pane={node.pane}
        tab={tab}
        focused={tab.focusedPaneId === node.pane.id}
        showHeader={showPaneHeader}
        slotIndex={slotByCellId.get(node.pane.id) ?? null}
      />
    );
  }

  if (node.type === "empty") {
    return (
      <GridSlotView
        tab={tab}
        slotIndex={slotByCellId.get(node.id) ?? 0}
        candidatePanes={candidatePanes}
      />
    );
  }

  const ratio = liveRatio ?? node.ratio;
  const isHorizontal = node.axis === "horizontal";

  const handlePointerDown = (event: React.PointerEvent) => {
    if (isGrid) {
      return;
    }
    event.preventDefault();
    const container = splitRef.current;
    if (!container) return;
    const rect = container.getBoundingClientRect();

    let latest = node.ratio;
    const onMove = (moveEvent: PointerEvent) => {
      const next = isHorizontal
        ? (moveEvent.clientX - rect.left) / Math.max(1, rect.width)
        : (moveEvent.clientY - rect.top) / Math.max(1, rect.height);
      latest = Math.min(0.9, Math.max(0.1, next));
      setLiveRatio(latest);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      setLiveRatio(null);
      void setRatio(node.id, latest);
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  return (
    <div ref={splitRef} className={`atlas-split atlas-split-${node.axis}`}>
      <div
        className="atlas-split-branch"
        style={{ flexGrow: ratio, flexBasis: 0 }}
      >
        <SplitNodeView
          node={node.first}
          tab={tab}
          isGrid={isGrid}
          showPaneHeader={showPaneHeader}
          slotByCellId={slotByCellId}
          candidatePanes={candidatePanes}
        />
      </div>

      <div
        className={`atlas-divider-handle atlas-divider-${node.axis}${
          isGrid ? " is-fixed" : ""
        }`}
        onPointerDown={handlePointerDown}
      />

      <div
        className="atlas-split-branch"
        style={{ flexGrow: 1 - ratio, flexBasis: 0 }}
      >
        <SplitNodeView
          node={node.second}
          tab={tab}
          isGrid={isGrid}
          showPaneHeader={showPaneHeader}
          slotByCellId={slotByCellId}
          candidatePanes={candidatePanes}
        />
      </div>
    </div>
  );
}

interface PaneContainerProps {
  pane: Pane;
  tab: Tab;
  focused: boolean;
  showHeader: boolean;
  slotIndex: number | null;
}

function PaneContainer({
  pane,
  tab,
  focused,
  showHeader,
  slotIndex,
}: PaneContainerProps) {
  const focusPane = useSessionStore((s) => s.focusPane);
  const closePane = useSessionStore((s) => s.closePane);
  const clearSlot = useSessionStore((s) => s.clearSlot);
  const setContextMenu = useSessionStore((s) => s.setContextMenu);
  const statusLine = useSessionStore((s) => s.paneStatusLines[pane.id] ?? null);
  const stopPaneProcess = useSessionStore((s) => s.stopPaneProcess);
  const dismissPaneStatus = useSessionStore((s) => s.dismissPaneStatus);

  const [runtime, setRuntime] = useState<PaneRuntimeState>(() =>
    terminalManager.getState(pane.id),
  );
  const [nowMs, setNowMs] = useState(() => Date.now());

  useEffect(() => {
    return terminalManager.subscribe(pane.id, setRuntime);
  }, [pane.id]);

  useEffect(() => {
    if (!pane.agent) return;
    const id = setInterval(() => setNowMs(Date.now()), 1000);
    return () => clearInterval(id);
  }, [pane.agent]);

  const title = paneDisplayTitle(pane);
  const exited = runtime.status === "exited";
  const agent = pane.agent;

  return (
    <div
      className={`atlas-pane-frame${focused ? " is-focused" : ""}`}
      onMouseDown={() => {
        if (!focused) {
          void focusPane(pane.id);
        }
      }}
    >
      {showHeader && (
        <div className="atlas-pane-header">
          <div className="atlas-pane-header-left">
            <span className="atlas-pane-header-cwd" title={pane.cwd}>
              {pathLeaf(pane.cwd)}
            </span>
            {agent ? (
              <>
                <StatusDot status={agent.state} />
                <span className="atlas-pane-header-title">{agent.displayName}</span>
                <span className="atlas-pane-header-shell">{agent.state}</span>
                <span className={`atlas-elapsed is-${agent.state}`}>
                  {formatElapsed(agent.sinceEpochMs, nowMs)}
                </span>
              </>
            ) : (
              <>
                <span className="atlas-pane-sep">·</span>
                <span className="atlas-pane-header-title">{title}</span>
                {pane.shellLabel && pane.shellLabel !== title && (
                  <>
                    <span className="atlas-pane-sep">·</span>
                    <span className="atlas-pane-header-shell">{pane.shellLabel}</span>
                  </>
                )}
              </>
            )}
            {exited && (
              <span className="atlas-pane-exited-tag">
                exited {runtime.exitCode ?? 0}
              </span>
            )}
          </div>
          <div className="atlas-pane-header-actions">
            {tab.gridShape !== null && slotIndex !== null && (
              <span className="atlas-pane-slot-tag">
                slot {slotIndex + 1}/{tab.gridShape}
              </span>
            )}
            {exited && (
              <button
                type="button"
                className="atlas-link-btn"
                onClick={(e) => {
                  e.stopPropagation();
                  void terminalManager.restartSession(pane.id);
                }}
              >
                Restart
              </button>
            )}
            {tab.gridShape !== null && slotIndex !== null && (
              <button
                type="button"
                className="atlas-pane-mini-btn"
                title="Move to tab"
                aria-label="Move to tab"
                onClick={(e) => {
                  e.stopPropagation();
                  void clearSlot(tab.id, slotIndex);
                }}
              >
                <IconMoveToTab size={11} />
              </button>
            )}
            <button
              type="button"
              className="atlas-pane-mini-btn"
              title="Close pane (Ctrl+Shift+W)"
              aria-label="Close pane"
              onClick={(e) => {
                e.stopPropagation();
                void closePane(pane.id);
              }}
            >
              <IconClose size={10} />
            </button>
          </div>
        </div>
      )}

      <div className="atlas-pane-body">
        <TerminalPane
          paneId={pane.id}
          shell={pane.shell}
          shellArgs={pane.shellArgs}
          shellLabel={pane.shellLabel}
          cwd={pane.cwd}
          focused={focused}
          onFocus={() => {
            if (!focused) {
              void focusPane(pane.id);
            }
          }}
          onContextMenu={(x, y) => setContextMenu({ paneId: pane.id, x, y })}
        />

        {runtime.status === "error" && runtime.error && (
          <div className="atlas-overlay-banner" role="alert">
            <div className="atlas-overlay-title">ConPTY session unavailable</div>
            <div className="atlas-overlay-detail">{runtime.error}</div>
          </div>
        )}
      </div>

      {statusLine && (
        <div className="atlas-pane-statusline">
          <span className="atlas-pane-statusline-msg">{statusLine.message}</span>
          {statusLine.kind === "confirmForceKill" && (
            <span className="atlas-pane-statusline-actions">
              <button
                type="button"
                className="atlas-link-btn atlas-link-danger"
                onClick={() => void stopPaneProcess(pane.id, "kill", true)}
              >
                Kill
              </button>
              <span className="atlas-pane-sep">·</span>
              <button
                type="button"
                className="atlas-link-btn"
                onClick={() => dismissPaneStatus(pane.id)}
              >
                Cancel
              </button>
            </span>
          )}
          {statusLine.kind === "hint" && statusLine.nextSignal && (
            <button
              type="button"
              className={`atlas-link-btn${
                statusLine.nextSignal === "kill" ? " atlas-link-danger" : ""
              }`}
              onClick={() => void stopPaneProcess(pane.id, statusLine.nextSignal!)}
            >
              {statusLine.nextSignal === "terminate" ? "Terminate" : "Force Kill"}
            </button>
          )}
          <button
            type="button"
            className="atlas-pane-mini-btn"
            aria-label="Dismiss status"
            onClick={() => dismissPaneStatus(pane.id)}
          >
            <IconClose size={9} />
          </button>
        </div>
      )}
    </div>
  );
}

interface GridSlotViewProps {
  tab: Tab;
  slotIndex: number;
  candidatePanes: Pane[];
}

function GridSlotView({ tab, slotIndex, candidatePanes }: GridSlotViewProps) {
  const session = useSessionStore((s) => s.session);
  const fillSlot = useSessionStore((s) => s.fillSlot);
  const openNewSessionPicker = useSessionStore((s) => s.openNewSessionPicker);
  const openSessionsWindow = useSessionStore((s) => s.openSessionsWindow);
  const [dragOver, setDragOver] = useState(false);

  const section = getFocusedSection(session);

  return (
    <div
      className={`atlas-grid-slot${dragOver ? " is-drop-target" : ""}`}
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes("application/x-atlasterm-pane")) {
          e.preventDefault();
          setDragOver(true);
        }
      }}
      onDragLeave={() => setDragOver(false)}
      onDrop={(e) => {
        e.preventDefault();
        setDragOver(false);
        const paneId = e.dataTransfer.getData("application/x-atlasterm-pane");
        if (paneId) {
          void fillSlot(tab.id, slotIndex, paneId);
        }
      }}
    >
      <span className="atlas-grid-slot-number">{slotIndex + 1}</span>
      <div className="atlas-grid-slot-actions">
        <select
          className="atlas-slot-select"
          value=""
          disabled={candidatePanes.length === 0}
          onChange={(e) => {
            if (e.target.value) {
              void fillSlot(tab.id, slotIndex, e.target.value);
            }
          }}
        >
          <option value="" disabled>
            {candidatePanes.length === 0
              ? "No other open sessions"
              : "Open session ▾"}
          </option>
          {candidatePanes.map((p) => (
            <option key={p.id} value={p.id}>
              {paneDisplayTitle(p)} · {p.shellLabel ?? "Shell"}
            </option>
          ))}
        </select>

        <button
          type="button"
          className="atlas-slot-link"
          onClick={() =>
            openNewSessionPicker({
              kind: "slot",
              tabId: tab.id,
              slot: slotIndex,
              defaultCwd: section?.root,
            })
          }
        >
          New session…
        </button>

        {section && (
          <button
            type="button"
            className="atlas-slot-link"
            onClick={() =>
              void openSessionsWindow({
                tab: "sessions",
                pickTarget: {
                  sectionId: section.id,
                  tabId: tab.id,
                  slot: slotIndex,
                },
              })
            }
          >
            Past session…
          </button>
        )}
      </div>
    </div>
  );
}
