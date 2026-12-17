import { useEffect, useState } from "react";
import { CollapsibleSection, StatusDot } from "../design/AtlasPrimitives";
import { sessionClient } from "../store/SessionClient";
import {
  getFocusedSection,
  getSelectedTab,
  useSessionStore,
} from "../store/sessionStore";
import {
  collectPanes,
  findPaneInNode,
  formatElapsed,
  formatRelativeTime,
  paneDisplayTitle,
  type AgentExplanation,
  type GitStatus,
  type SessionRecord,
  type StopTargets,
} from "../store/sessionTypes";
import { tauriPtyTransport } from "../terminal/PtyClient";
import { terminalManager, type PaneRuntimeState } from "../terminal/TerminalManager";
import { CommandsTab } from "./CommandsTab";
import { formatAheadBehind, formatDirty } from "./worktreeModel";

const GIT_STATUS_REFRESH_MS = 10_000;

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

export function Inspector({ width }: { width?: number }) {
  const session = useSessionStore((s) => s.session);
  const openNewSessionPicker = useSessionStore((s) => s.openNewSessionPicker);
  const toggleZoom = useSessionStore((s) => s.toggleZoom);
  const closePane = useSessionStore((s) => s.closePane);
  const stopPaneProcess = useSessionStore((s) => s.stopPaneProcess);
  const restartAgentInPane = useSessionStore((s) => s.restartAgentInPane);
  const inspectorTab = useSessionStore((s) => s.inspectorTab);
  const setInspectorTab = useSessionStore((s) => s.setInspectorTab);
  const setSectionLoggingDisabled = useSessionStore((s) => s.setSectionLoggingDisabled);
  const openSessionsWindow = useSessionStore((s) => s.openSessionsWindow);
  const registryVersion = useSessionStore((s) => s.registryVersion);

  const section = getFocusedSection(session);
  const tab = getSelectedTab(session);
  const focusedPane = tab
    ? (tab.focusedPaneId ? findPaneInNode(tab.layout, tab.focusedPaneId) : null) ??
      collectPanes(tab.layout)[0] ??
      null
    : null;

  const [runtime, setRuntime] = useState<PaneRuntimeState | null>(null);
  const [explanation, setExplanation] = useState<AgentExplanation | null>(null);
  const [stopTargets, setStopTargets] = useState<StopTargets | null>(null);
  const [paneSessionRecord, setPaneSessionRecord] = useState<SessionRecord | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [gitStatus, setGitStatus] = useState<GitStatus | null>(null);
  const [gitStatusLoaded, setGitStatusLoaded] = useState(false);
  const [setupError, setSetupError] = useState<string | null>(null);

  const sectionId = section?.id ?? null;
  const sectionRoot = section?.root ?? null;
  const inspectorVisible = session?.inspectorVisible ?? false;

  const focusedPaneId = focusedPane?.id ?? null;
  const agentState = focusedPane?.agent?.state ?? null;
  const agentReason = focusedPane?.agent?.reason ?? null;

  useEffect(() => {
    if (!focusedPaneId) {
      setRuntime(null);
      return;
    }
    return terminalManager.subscribe(focusedPaneId, setRuntime);
  }, [focusedPaneId]);

  useEffect(() => {
    if (!focusedPaneId || !agentState) {
      setExplanation(null);
      return;
    }
    void sessionClient
      .explainAgent(focusedPaneId)
      .then(setExplanation)
      .catch(() => setExplanation(null));
  }, [focusedPaneId, agentState, agentReason]);

  useEffect(() => {
    if (!focusedPaneId) {
      setStopTargets(null);
      return;
    }
    let cancelled = false;
    const refresh = () => {
      void sessionClient
        .getPaneProcesses(focusedPaneId)
        .then((t) => {
          if (!cancelled) setStopTargets(t);
        })
        .catch(() => {
          if (!cancelled) setStopTargets(null);
        });
    };
    refresh();
    const id = setInterval(() => {
      setNowMs(Date.now());
      refresh();
    }, 1500);
    return () => {
      cancelled = true;
      clearInterval(id);
    };
  }, [focusedPaneId]);

  useEffect(() => {
    if (!focusedPaneId) {
      setPaneSessionRecord(null);
      return;
    }
    void sessionClient
      .getPaneRegistrySession(focusedPaneId)
      .then(setPaneSessionRecord)
      .catch(() => setPaneSessionRecord(null));
  }, [focusedPaneId, agentState, registryVersion]);

  // Git status for the section root: on section change, every 10 s while visible,
  // and on each registry bump (every command end).
  useEffect(() => {
    setGitStatus(null);
    setGitStatusLoaded(false);
    setSetupError(null);
  }, [sectionId, sectionRoot]);

  useEffect(() => {
    if (!sectionRoot || !inspectorVisible) {
      return;
    }
    let cancelled = false;
    const refresh = () => {
      void sessionClient
        .worktreeStatus(sectionRoot)
        .then((s) => {
          if (cancelled) return;
          setGitStatus(s);
          setGitStatusLoaded(true);
        })
        .catch(() => {
          if (cancelled) return;
          setGitStatus(null);
          setGitStatusLoaded(true);
        });
    };
    refresh();
    const id = setInterval(refresh, GIT_STATUS_REFRESH_MS);
    return () => {
      cancelled = true;
      clearInterval(id);
    };
  }, [sectionRoot, inspectorVisible, registryVersion]);

  if (!session || !session.inspectorVisible) {
    return null;
  }

  const bootstrapState = section?.worktreeBootstrap ?? null;

  const agent = focusedPane?.agent ?? null;
  const targetCount = stopTargets?.all.length ?? 0;

  return (
    <aside className="atlas-inspector" style={width ? { width } : undefined}>
      <div className="atlas-inspector-tabs" role="tablist">
        <button
          type="button"
          role="tab"
          aria-selected={inspectorTab === "info"}
          className={`atlas-inspector-tab${inspectorTab === "info" ? " is-active" : ""}`}
          onClick={() => setInspectorTab("info")}
        >
          Info
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={inspectorTab === "commands"}
          className={`atlas-inspector-tab${inspectorTab === "commands" ? " is-active" : ""}`}
          onClick={() => setInspectorTab("commands")}
          title="Commands & Saved (Ctrl+Alt+C)"
        >
          Commands
        </button>
      </div>

      {!focusedPane ? (
        <div className="atlas-inspector-empty">
          <div className="atlas-inspector-empty-title">No Pane Selected</div>
          <div className="atlas-inspector-empty-sub">
            Start a session or fill a layout slot.
          </div>
        </div>
      ) : inspectorTab === "commands" ? (
        <CommandsTab pane={focusedPane} section={section} />
      ) : (
        <div className="atlas-inspector-body">
          <CollapsibleSection title="AGENT" storageKey="inspector.section.agent">
            {!agent ? (
              <div className="atlas-inspector-muted">
                No agent detected — run claude, agy, codex, or gemini in this pane.
              </div>
            ) : (
              <div className="atlas-inspector-stack">
                <LabeledField label="Kind" value={agent.displayName} />
                <div className="atlas-field-row">
                  <div className="atlas-field-row-label">State</div>
                  <div className="atlas-agent-state-inline">
                    <StatusDot status={agent.state} />
                    <span>{agent.state}</span>
                    <span className="atlas-pane-sep">·</span>
                    <span className={`atlas-elapsed is-${agent.state}`}>
                      {formatElapsed(agent.sinceEpochMs, nowMs)}
                    </span>
                  </div>
                </div>
                <div className="atlas-field-row">
                  <div className="atlas-field-row-label">Why</div>
                  <div className="atlas-explain-box atlas-mono">
                    {explanation?.reason ?? agent.reason}
                  </div>
                </div>
                <LabeledField
                  label="PID"
                  value={agent.pid != null ? String(agent.pid) : "—"}
                  mono
                />
                {agent.commandLine && (
                  <LabeledField label="Command" value={agent.commandLine} mono />
                )}
                {paneSessionRecord && (
                  <div className="atlas-field-row">
                    <div className="atlas-field-row-label">History</div>
                    <div className="atlas-history-inline">
                      <span>
                        Session{" "}
                        {(paneSessionRecord.sessionRef ?? paneSessionRecord.id).slice(
                          0,
                          8,
                        )}{" "}
                        · started {formatRelativeTime(paneSessionRecord.startedAt)}
                        {paneSessionRecord.timesResumed > 0
                          ? ` · resumed ×${paneSessionRecord.timesResumed}`
                          : ""}
                      </span>
                      <button
                        type="button"
                        className="atlas-link-btn"
                        onClick={() =>
                          void openSessionsWindow({
                            tab: "sessions",
                            search:
                              paneSessionRecord.sessionRef ?? paneSessionRecord.id,
                          })
                        }
                      >
                        Show in Sessions
                      </button>
                    </div>
                  </div>
                )}
                <div className="atlas-inspector-actions">
                  <button
                    type="button"
                    className="atlas-btn"
                    onClick={() => {
                      void tauriPtyTransport.writePane(focusedPane.id, "\r");
                      terminalManager.focus(focusedPane.id);
                    }}
                  >
                    Send ↩
                  </button>
                  <button
                    type="button"
                    className="atlas-btn"
                    onClick={() => {
                      void tauriPtyTransport.writePane(focusedPane.id, "y\r");
                      terminalManager.focus(focusedPane.id);
                    }}
                  >
                    Send y↩
                  </button>
                  <button
                    type="button"
                    className="atlas-btn"
                    onClick={() =>
                      void restartAgentInPane(focusedPane.id, agent.kindId)
                    }
                  >
                    Restart Agent
                  </button>
                </div>
              </div>
            )}
          </CollapsibleSection>

          {section && (
            <CollapsibleSection
              title="SECTION"
              storageKey="inspector.section.workspace"
            >
              <div className="atlas-inspector-stack">
                <LabeledField label="Name" value={section.name} />
                <LabeledField label="Default Folder" value={section.root} mono />
                {gitStatus ? (
                  <>
                    <LabeledField
                      label="Branch"
                      value={
                        section.isWorktree
                          ? `${gitStatus.branch} (worktree)`
                          : gitStatus.branch
                      }
                      mono
                    />
                    <LabeledField
                      label="Ahead / behind"
                      value={formatAheadBehind(gitStatus)}
                    />
                    <LabeledField label="Dirty" value={formatDirty(gitStatus.dirtyCount)} />
                  </>
                ) : gitStatusLoaded ? (
                  <div className="atlas-field-row">
                    <div className="atlas-field-row-value">Git: Not a repository</div>
                  </div>
                ) : (
                  section.branch && (
                    <LabeledField
                      label="Branch"
                      value={
                        section.isWorktree
                          ? `${section.branch} (worktree)`
                          : section.branch
                      }
                      mono
                    />
                  )
                )}
                {bootstrapState && (
                  <>
                    <LabeledField
                      label="Bootstrap"
                      value={`${bootstrapState.copied} copied · ${bootstrapState.linked.length} linked · ${bootstrapState.skipped} skipped`}
                    />
                    {bootstrapState.setup && (
                      <LabeledField label="Setup" value={bootstrapState.setup} mono />
                    )}
                    {bootstrapState.setup && (
                      <div className="atlas-inspector-actions">
                        <button
                          type="button"
                          className="atlas-btn"
                          onClick={() => {
                            setSetupError(null);
                            void sessionClient
                              .worktreeRerunSetup(section.id)
                              .catch((err: unknown) =>
                                setSetupError(
                                  err instanceof Error ? err.message : String(err),
                                ),
                              );
                          }}
                        >
                          Re-run setup
                        </button>
                      </div>
                    )}
                    {setupError && (
                      <div className="atlas-inspector-error" role="alert">
                        {setupError}
                      </div>
                    )}
                  </>
                )}
                <label className="atlas-checkbox-label">
                  <input
                    type="checkbox"
                    checked={!section.loggingDisabled}
                    onChange={(e) =>
                      void setSectionLoggingDisabled(section.id, !e.target.checked)
                    }
                  />
                  <span>Log commands in this section</span>
                </label>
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
            title="STOP PROCESS"
            storageKey="inspector.section.stop"
          >
            <div className="atlas-inspector-stack">
              <div className="atlas-inspector-muted">
                {stopTargets
                  ? targetCount > 1
                    ? `${stopTargets.leader.name} + ${targetCount - 1} processes`
                    : `${stopTargets.leader.name} (1 process)`
                  : "Nothing running — shell is at its prompt"}
              </div>
              <div className="atlas-inspector-actions">
                <button
                  type="button"
                  className="atlas-btn"
                  disabled={!stopTargets}
                  title="Send Ctrl+C interrupt (Ctrl+Shift+.)"
                  onClick={() => void stopPaneProcess(focusedPane.id, "interrupt")}
                >
                  Interrupt
                </button>
                <button
                  type="button"
                  className="atlas-btn"
                  disabled={!stopTargets}
                  title="Terminate foreground process tree without closing the shell"
                  onClick={() => void stopPaneProcess(focusedPane.id, "terminate")}
                >
                  Terminate
                </button>
                <button
                  type="button"
                  className="atlas-btn atlas-btn-danger"
                  disabled={!stopTargets}
                  title="Force kill all non-shell descendants"
                  onClick={() => void stopPaneProcess(focusedPane.id, "kill")}
                >
                  Force Kill
                </button>
              </div>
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
                onClick={() => void terminalManager.restartSession(focusedPane.id)}
              >
                Restart Shell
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
