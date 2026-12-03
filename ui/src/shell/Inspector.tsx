import { useEffect, useState } from "react";
import { CollapsibleSection } from "../design/AtlasPrimitives";
import {
  getFocusedSection,
  getSelectedTab,
  useSessionStore,
} from "../store/sessionStore";
import {
  collectPanes,
  findPaneInNode,
  paneDisplayTitle,
} from "../store/sessionTypes";
import { terminalManager, type PaneRuntimeState } from "../terminal/TerminalManager";

function LabeledField({
  label,
  value,
  mono = false,
}: {
  label: string;
  value: string;
  mono?: boolean;
}) {
  return (
    <div className="atlas-field-row">
      <div className="atlas-field-row-label">{label}</div>
      <div className={`atlas-field-row-value${mono ? " atlas-mono" : ""}`}>
        {value}
      </div>
    </div>
  );
}

export function Inspector() {
  const session = useSessionStore((s) => s.session);
  const openNewSessionPicker = useSessionStore((s) => s.openNewSessionPicker);
  const toggleZoom = useSessionStore((s) => s.toggleZoom);
  const closePane = useSessionStore((s) => s.closePane);

  const section = getFocusedSection(session);
  const tab = getSelectedTab(session);
  const focusedPane = tab
    ? (tab.focusedPaneId ? findPaneInNode(tab.layout, tab.focusedPaneId) : null) ??
      collectPanes(tab.layout)[0] ??
      null
    : null;

  const [runtime, setRuntime] = useState<PaneRuntimeState | null>(null);

  useEffect(() => {
    if (!focusedPane) {
      setRuntime(null);
      return;
    }
    return terminalManager.subscribe(focusedPane.id, setRuntime);
  }, [focusedPane]);

  if (!session || !session.inspectorVisible) {
    return null;
  }

  return (
    <aside className="atlas-inspector">
      {!focusedPane ? (
        <div className="atlas-inspector-empty">
          <div className="atlas-inspector-empty-title">No Pane Selected</div>
          <div className="atlas-inspector-empty-sub">
            Start a session or fill a layout slot.
          </div>
        </div>
      ) : (
        <div className="atlas-inspector-body">
          {section && (
            <CollapsibleSection
              title="SECTION"
              storageKey="inspector.section.workspace"
            >
              <div className="atlas-inspector-stack">
                <LabeledField label="Name" value={section.name} />
                <LabeledField label="Default Folder" value={section.root} mono />
                {section.branch && (
                  <LabeledField
                    label="Branch"
                    value={
                      section.isWorktree
                        ? `${section.branch} (worktree)`
                        : section.branch
                    }
                    mono
                  />
                )}
              </div>
            </CollapsibleSection>
          )}

          <CollapsibleSection title="PANE" storageKey="inspector.section.pane">
            <div className="atlas-inspector-stack">
              <LabeledField label="Title" value={paneDisplayTitle(focusedPane)} />
              <LabeledField
                label="Shell"
                value={focusedPane.shellLabel ?? runtime?.shellLabel ?? "Default"}
              />
              <LabeledField
                label="Status"
                value={
                  runtime?.status === "exited"
                    ? `exited (${runtime.exitCode ?? 0})`
                    : (runtime?.status ?? "idle")
                }
              />
              <LabeledField
                label="PID"
                value={runtime?.pid != null ? String(runtime.pid) : "—"}
                mono
              />
              <LabeledField
                label="Size"
                value={runtime ? `${runtime.cols} × ${runtime.rows}` : "—"}
                mono
              />
              <LabeledField label="CWD" value={focusedPane.cwd} mono />
            </div>
          </CollapsibleSection>

          <CollapsibleSection
            title="ACTIONS"
            storageKey="inspector.section.actions"
          >
            <div className="atlas-inspector-actions">
              <button
                type="button"
                className="atlas-btn"
                disabled={runtime?.status !== "running"}
                onClick={() => terminalManager.sendInterrupt(focusedPane.id)}
              >
                Interrupt
              </button>
              <button
                type="button"
                className="atlas-btn"
                onClick={() => void terminalManager.restartSession(focusedPane.id)}
              >
                Restart
              </button>
              <button
                type="button"
                className="atlas-btn"
                onClick={() =>
                  openNewSessionPicker({
                    kind: "split",
                    paneId: focusedPane.id,
                    axis: "horizontal",
                    defaultCwd: focusedPane.cwd,
                  })
                }
              >
                Split Right…
              </button>
              <button
                type="button"
                className="atlas-btn"
                onClick={() =>
                  openNewSessionPicker({
                    kind: "split",
                    paneId: focusedPane.id,
                    axis: "vertical",
                    defaultCwd: focusedPane.cwd,
                  })
                }
              >
                Split Down…
              </button>
              <button
                type="button"
                className="atlas-btn"
                onClick={() => void toggleZoom(focusedPane.id)}
              >
                {tab?.zoomedPaneId === focusedPane.id ? "Unzoom" : "Zoom"}
              </button>
              <button
                type="button"
                className="atlas-btn atlas-btn-danger"
                onClick={() => void closePane(focusedPane.id)}
              >
                Close Pane
              </button>
            </div>
          </CollapsibleSection>
        </div>
      )}
    </aside>
  );
}
