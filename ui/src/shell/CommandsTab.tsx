import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import { IconPlay, IconPlus, IconSearch, IconStar } from "../design/AtlasIcons";
import { CollapsibleSection, StatusDot } from "../design/AtlasPrimitives";
import { sessionClient } from "../store/SessionClient";
import { useSessionStore } from "../store/sessionStore";
import {
  formatDuration,
  type Pane,
  type PaneCommandsPayload,
  type RankedCommand,
  type SavedCommand,
  type SavedCommandScope,
  type ShellCommandRecord,
  type Workspace,
} from "../store/sessionTypes";
import { terminalManager } from "../terminal/TerminalManager";
import {
  UNDO_WINDOW_MS,
  countChipLabel,
  exitDotStatus,
  isCommandStarred,
  isSavedDeleteKey,
  isUndoShortcut,
  restoreInput,
  savedEntryToRemove,
} from "./commandsModel";

interface CommandsTabProps {
  pane: Pane;
  section: Workspace | null;
}

interface EditorState {
  id: string | null;
  name: string;
  text: string;
  scope: SavedCommandScope;
  sourceCommandId: number | null;
}

export function CommandsTab({ pane, section }: CommandsTabProps) {
  const registryVersion = useSessionStore((s) => s.registryVersion);
  const savedEditorDraft = useSessionStore((s) => s.savedEditorDraft);
  const clearSavedEditorDraft = useSessionStore((s) => s.clearSavedEditorDraft);
  const showPaneStatusToast = useSessionStore((s) => s.showPaneStatusToast);
  const runSavedCommandInNewTab = useSessionStore((s) => s.runSavedCommandInNewTab);
  const openSessionsWindow = useSessionStore((s) => s.openSessionsWindow);

  const [paneData, setPaneData] = useState<PaneCommandsPayload>({
    sessionId: null,
    loggingDisabled: Boolean(section?.loggingDisabled),
    commands: [],
    recentUnique: [],
    savedSourceIds: [],
  });
  const [ranked, setRanked] = useState<RankedCommand[]>([]);
  const [undo, setUndo] = useState<{
    name: string;
    entry: SavedCommand;
    order: string[];
  } | null>(null);
  const undoTimer = useRef<number | null>(null);
  const [savedList, setSavedList] = useState<SavedCommand[]>([]);
  const [historyQuery, setHistoryQuery] = useState("");
  const [expandedId, setExpandedId] = useState<number | null>(null);
  const [editor, setEditor] = useState<EditorState | null>(null);
  const [rowMenu, setRowMenu] = useState<{
    cmd: SavedCommand;
    x: number;
    y: number;
  } | null>(null);

  const sectionId = section?.id ?? null;
  const agentKind = pane.agent?.kindId ?? null;

  const refresh = useCallback(() => {
    void sessionClient
      .getPaneCommands(pane.id, { limit: 20 })
      .then(setPaneData)
      .catch(() => {});

    void sessionClient
      .rankedCommands({ limit: 10, matching: historyQuery.trim() || undefined })
      .then(setRanked)
      .catch(() => {});

    void sessionClient
      .listSavedCommands({
        paneId: pane.id,
        sectionId,
        agentKind,
      })
      .then(setSavedList)
      .catch(() => {});
  }, [pane.id, sectionId, agentKind, historyQuery]);

  useEffect(() => {
    refresh();
  }, [refresh, registryVersion]);

  useEffect(() => {
    if (!savedEditorDraft) return;
    setEditor({
      id: null,
      name: savedEditorDraft.name,
      text: savedEditorDraft.text,
      scope: savedEditorDraft.scope,
      sourceCommandId: null,
    });
    clearSavedEditorDraft();
  }, [savedEditorDraft, clearSavedEditorDraft]);

  useEffect(() => {
    if (!rowMenu) return;
    const close = () => setRowMenu(null);
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [rowMenu]);

  const savedSourceSet = useMemo(
    () => new Set(paneData.savedSourceIds),
    [paneData.savedSourceIds],
  );

  const scopeCounts = useMemo(() => {
    let sessionCount = 0;
    let sectionCount = 0;
    let allCount = 0;
    for (const item of savedList) {
      if (item.scope === "session") sessionCount += 1;
      else if (item.scope === "section") sectionCount += 1;
      else allCount += 1;
    }
    return { sessionCount, sectionCount, allCount };
  }, [savedList]);

  const ownerForScope = (scope: SavedCommandScope): string | null => {
    if (scope === "session") return paneData.sessionId;
    if (scope === "section") return sectionId;
    return null;
  };

  const handleSendText = async (name: string, text: string, enter: boolean) => {
    await sessionClient.runSavedCommand(pane.id, text, enter);
    terminalManager.focus(pane.id);
    if (!enter) {
      showPaneStatusToast(pane.id, `Inserted ${name} — Enter runs it`, 4000);
    }
  };

  const handleSaveEditor = async () => {
    if (!editor || !editor.text.trim()) return;
    const scope =
      editor.scope === "session" && !paneData.sessionId
        ? "all"
        : editor.scope === "section" && !sectionId
          ? "all"
          : editor.scope;
    await sessionClient.saveCommand({
      id: editor.id,
      scope,
      owner: ownerForScope(scope),
      name: editor.name.trim(),
      text: editor.text,
      sourceCommandId: editor.sourceCommandId,
    });
    setEditor(null);
    refresh();
  };

  const isStarred = (command: string, row: ShellCommandRecord): boolean =>
    savedSourceSet.has(row.id) || isCommandStarred(savedList, command, [row.id]);

  const clearUndoTimer = () => {
    if (undoTimer.current !== null) {
      window.clearTimeout(undoTimer.current);
      undoTimer.current = null;
    }
  };

  useEffect(() => clearUndoTimer, []);

  const deleteSaved = async (cmd: SavedCommand) => {
    const order = savedList.map((c) => c.id);
    await sessionClient.deleteSavedCommand(cmd.id);
    clearUndoTimer();
    setUndo({ name: cmd.name, entry: cmd, order });
    undoTimer.current = window.setTimeout(() => {
      undoTimer.current = null;
      setUndo(null);
    }, UNDO_WINDOW_MS);
    refresh();
  };

  const handleUndo = async () => {
    if (!undo) return;
    const { entry, order } = undo;
    clearUndoTimer();
    setUndo(null);
    await sessionClient.saveCommand(restoreInput(entry));
    await sessionClient.reorderSavedCommands(order);
    refresh();
  };

  const handleToggleStar = async (command: string, row: ShellCommandRecord) => {
    const existing = savedEntryToRemove(savedList, command, [row.id]);
    if (existing) {
      await deleteSaved(existing);
      return;
    }
    if (savedSourceSet.has(row.id)) {
      await sessionClient.deleteSavedCommandBySource(row.id);
    } else {
      await sessionClient.saveCommand({
        scope: "all",
        owner: null,
        name: command.slice(0, 32),
        text: command,
        sourceCommandId: row.id,
      });
    }
    refresh();
  };

  const handleMoveScope = async (cmd: SavedCommand, scope: SavedCommandScope) => {
    await sessionClient.moveSavedCommand(cmd.id, scope, ownerForScope(scope));
    refresh();
  };

  const handleDeleteSaved = (cmd: SavedCommand) => deleteSaved(cmd);

  const handleRootKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (!isUndoShortcut(e.nativeEvent) || !undo) return;
    const tag = (e.target as HTMLElement).tagName;
    if (tag === "INPUT" || tag === "TEXTAREA") return;
    e.preventDefault();
    void handleUndo();
  };

  return (
    <div className="atlas-inspector-body" onKeyDown={handleRootKeyDown}>
      {undo && (
        <div className="atlas-undo-bar" role="status">
          <span>Deleted {undo.name}</span>
          <button type="button" className="atlas-link-btn" onClick={() => void handleUndo()}>
            Undo
          </button>
        </div>
      )}

      {/* Saved commands */}
      <CollapsibleSection
        title="SAVED"
        storageKey="inspector.commands.saved"
        accessory={
          <div className="atlas-cmd-chips">
            {scopeCounts.sessionCount > 0 && (
              <span className="atlas-cmd-chip">session · {scopeCounts.sessionCount}</span>
            )}
            {scopeCounts.sectionCount > 0 && (
              <span className="atlas-cmd-chip">section · {scopeCounts.sectionCount}</span>
            )}
            {scopeCounts.allCount > 0 && (
              <span className="atlas-cmd-chip">all · {scopeCounts.allCount}</span>
            )}
            <button
              type="button"
              className="atlas-sb-mini-btn"
              title="Add saved command"
              aria-label="Add saved command"
              onClick={() =>
                setEditor({
                  id: null,
                  name: "",
                  text: "",
                  scope: "all",
                  sourceCommandId: null,
                })
              }
            >
              <IconPlus size={11} />
            </button>
          </div>
        }
      >
        {editor && (
          <div
            className="atlas-saved-editor"
            onKeyDown={(e) => {
              if (e.key === "Escape") setEditor(null);
              if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
                e.preventDefault();
                void handleSaveEditor();
              }
            }}
          >
            <input
              type="text"
              className="atlas-input"
              placeholder="Name (optional — defaults to command)"
              value={editor.name}
              autoFocus
              onChange={(e) => setEditor({ ...editor, name: e.target.value })}
            />
            <textarea
              className="atlas-textarea atlas-mono"
              rows={3}
              placeholder="Command or prompt text to send…"
              value={editor.text}
              onChange={(e) => setEditor({ ...editor, text: e.target.value })}
            />
            <div className="atlas-saved-editor-footer">
              <div className="atlas-control-group" role="group" aria-label="Scope">
                {(["session", "section", "all"] as SavedCommandScope[]).map((sc) => (
                  <button
                    key={sc}
                    type="button"
                    disabled={
                      (sc === "session" && !paneData.sessionId) ||
                      (sc === "section" && !sectionId)
                    }
                    className={`atlas-placement-btn${
                      editor.scope === sc ? " is-active" : ""
                    }`}
                    onClick={() => setEditor({ ...editor, scope: sc })}
                  >
                    {sc === "session" ? "Session" : sc === "section" ? "Section" : "All"}
                  </button>
                ))}
              </div>
              <div className="atlas-saved-editor-btns">
                <button
                  type="button"
                  className="atlas-btn"
                  onClick={() => setEditor(null)}
                >
                  Cancel
                </button>
                <button
                  type="button"
                  className="atlas-btn atlas-btn-primary"
                  disabled={!editor.text.trim()}
                  onClick={() => void handleSaveEditor()}
                >
                  Save
                </button>
              </div>
            </div>
          </div>
        )}

        {savedList.length === 0 ? (
          <div className="atlas-inspector-muted">
            Nothing saved yet — star a command in History, or select text in the terminal
            and press Ctrl+Shift+S.
          </div>
        ) : (
          <div className="atlas-cmd-list">
            {savedList.map((cmd) => (
              <div
                key={cmd.id}
                className="atlas-saved-row"
                tabIndex={0}
                onKeyDown={(e) => {
                  if (e.target !== e.currentTarget || !isSavedDeleteKey(e.key)) return;
                  e.preventDefault();
                  void handleDeleteSaved(cmd);
                }}
                title="Click to insert · Ctrl+Click to run · Right-click for options"
                onClick={(e) =>
                  void handleSendText(cmd.name, cmd.text, e.ctrlKey || e.metaKey)
                }
                onContextMenu={(e) => {
                  e.preventDefault();
                  setRowMenu({ cmd, x: e.clientX, y: e.clientY });
                }}
              >
                <button
                  type="button"
                  className="atlas-cmd-play-btn"
                  title="Insert (Ctrl+Click to run)"
                  aria-label={`Insert ${cmd.name}`}
                  onClick={(e) => {
                    e.stopPropagation();
                    void handleSendText(cmd.name, cmd.text, e.ctrlKey || e.metaKey);
                  }}
                >
                  <IconPlay size={9} />
                </button>
                <div className="atlas-saved-row-main">
                  <span className="atlas-saved-name">{cmd.name}</span>
                  <span className="atlas-saved-preview atlas-mono">
                    {cmd.text.replace(/\s+/g, " ")}
                  </span>
                </div>
                {cmd.scope === "section" && (
                  <span className="atlas-scope-glyph" title="Section scope">
                    §
                  </span>
                )}
                {cmd.scope === "all" && (
                  <span className="atlas-scope-glyph" title="All sessions">
                    ∞
                  </span>
                )}
                <button
                  type="button"
                  className="atlas-saved-remove"
                  title="Remove from Saved"
                  aria-label={`Remove ${cmd.name} from Saved`}
                  onClick={(e) => {
                    e.stopPropagation();
                    void handleDeleteSaved(cmd);
                  }}
                >
                  <IconStar size={11} filled />
                </button>
              </div>
            ))}
          </div>
        )}
      </CollapsibleSection>

      {/* Recent unique commands in this session */}
      {paneData.recentUnique.length > 0 && (
        <CollapsibleSection
          title="RECENT IN THIS SESSION"
          storageKey="inspector.commands.recent"
        >
          <div className="atlas-cmd-list atlas-recent-scroll">
            {paneData.recentUnique.map((row) => {
              const starred = isStarred(row.command, row);
              return (
                <div
                  key={row.id}
                  className="atlas-cmd-row"
                  title="Click to insert · Ctrl+Click to run"
                  onClick={(e) =>
                    void handleSendText(
                      row.command.slice(0, 28),
                      row.command,
                      e.ctrlKey || e.metaKey,
                    )
                  }
                >
                  <span className="atlas-cmd-play">
                    <IconPlay size={9} />
                  </span>
                  <span className="atlas-cmd-line atlas-mono">{row.command}</span>
                  <button
                    type="button"
                    className={`atlas-cmd-star${starred ? " is-saved" : ""}`}
                    title={starred ? "Remove from Saved" : "Save command"}
                    aria-label={starred ? "Unsave command" : "Save command"}
                    onClick={(e) => {
                      e.stopPropagation();
                      void handleToggleStar(row.command, row);
                    }}
                  >
                    <IconStar size={11} filled={starred} />
                  </button>
                </div>
              );
            })}
          </div>
        </CollapsibleSection>
      )}

      {/* Command history */}
      <CollapsibleSection
        title="HISTORY"
        storageKey="inspector.commands.history"
        accessory={
          <button
            type="button"
            className="atlas-link-btn"
            onClick={() =>
              void openSessionsWindow({
                tab: "commands",
                sessionId: paneData.sessionId ?? undefined,
                search: historyQuery.trim() || undefined,
              })
            }
          >
            Show all
          </button>
        }
      >
        <div className="atlas-inspector-stack">
          {paneData.loggingDisabled && (
            <div className="atlas-inspector-muted">
              Command logging is off for this section.
            </div>
          )}
          <div className="atlas-search-wrap">
            <IconSearch size={11} />
            <input
              type="text"
              className="atlas-search-input"
              placeholder="Filter command or output…"
              value={historyQuery}
              onChange={(e) => setHistoryQuery(e.target.value)}
            />
          </div>

          {ranked.length === 0 ? (
            <div className="atlas-inspector-muted">
              Commands run in PowerShell or Git Bash appear here automatically.
            </div>
          ) : (
            <div className="atlas-cmd-list">
              {ranked.map(({ command, count, lastRun: row }) => {
                const isExpanded = expandedId === row.id;
                const starred = isStarred(command, row);
                const chip = countChipLabel(count);
                const duration = row.endedAt !== null ? row.endedAt - row.startedAt : null;
                const skippedBytes =
                  row.truncated && row.output !== null
                    ? Math.max(0, row.outputBytes - row.output.length)
                    : 0;

                return (
                  <div key={row.id} className="atlas-history-item">
                    <div
                      className={`atlas-cmd-row${isExpanded ? " is-expanded" : ""}`}
                      title="Double-click to insert · Ctrl+double-click to run"
                      onClick={() => setExpandedId(isExpanded ? null : row.id)}
                      onDoubleClick={(e) =>
                        void handleSendText(command.slice(0, 28), command, e.ctrlKey || e.metaKey)
                      }
                      onContextMenu={(e) => {
                        e.preventDefault();
                        setEditor({
                          id: null,
                          name: command.slice(0, 32),
                          text: command,
                          scope: "all",
                          sourceCommandId: row.id,
                        });
                      }}
                    >
                      <button
                        type="button"
                        className={`atlas-cmd-star${starred ? " is-saved" : ""}`}
                        title={starred ? "Remove from Saved" : "Save command"}
                        aria-label={starred ? "Unsave command" : "Save command"}
                        onClick={(e) => {
                          e.stopPropagation();
                          void handleToggleStar(command, row);
                        }}
                        onDoubleClick={(e) => e.stopPropagation()}
                      >
                        <IconStar size={11} filled={starred} />
                      </button>
                      <StatusDot status={exitDotStatus(row)} />
                      <span className="atlas-cmd-line atlas-mono is-tail" title={command}>
                        <bdi>{command}</bdi>
                      </span>
                      {chip && <span className="atlas-cmd-count atlas-mono">{chip}</span>}
                      <span className="atlas-cmd-dur atlas-mono">
                        {formatDuration(duration)}
                      </span>
                    </div>

                    {isExpanded && (
                      <div className="atlas-history-detail">
                        <div className="atlas-history-meta">
                          <span>exit {row.exitCode !== null ? row.exitCode : "—"}</span>
                          <span>·</span>
                          <span className="atlas-mono">{row.cwd || "—"}</span>
                          <button
                            type="button"
                            className="atlas-link-btn"
                            onClick={() =>
                              void handleSendText(command.slice(0, 24), command, true)
                            }
                          >
                            Run again
                          </button>
                        </div>
                        {row.truncated && skippedBytes > 0 && (
                          <div className="atlas-history-truncated">
                            … {Math.max(1, Math.round(skippedBytes / 1024))} KB skipped …
                          </div>
                        )}
                        <pre className="atlas-history-output atlas-mono">
                          {row.output?.trim() ? row.output : "(no captured output)"}
                        </pre>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </CollapsibleSection>

      {/* Saved command context menu */}
      {rowMenu && (
        <div
          className="atlas-context-menu"
          style={{ left: Math.min(rowMenu.x, window.innerWidth - 210), top: rowMenu.y }}
          role="menu"
          onMouseDown={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            className="atlas-menu-item"
            onClick={() => {
              const cmd = rowMenu.cmd;
              setRowMenu(null);
              void handleSendText(cmd.name, cmd.text, false);
            }}
          >
            <span>Insert at Prompt</span>
          </button>
          <button
            type="button"
            className="atlas-menu-item"
            onClick={() => {
              const cmd = rowMenu.cmd;
              setRowMenu(null);
              void handleSendText(cmd.name, cmd.text, true);
            }}
          >
            <span>Run</span>
            <span className="atlas-menu-kbd">Ctrl+Click</span>
          </button>
          <button
            type="button"
            className="atlas-menu-item"
            onClick={() => {
              const cmd = rowMenu.cmd;
              setRowMenu(null);
              void runSavedCommandInNewTab(cmd.text, pane.cwd);
            }}
          >
            <span>Run in New Tab</span>
          </button>
          <div className="atlas-menu-sep" />
          <button
            type="button"
            className="atlas-menu-item"
            onClick={() => {
              const cmd = rowMenu.cmd;
              setRowMenu(null);
              setEditor({
                id: cmd.id,
                name: cmd.name,
                text: cmd.text,
                scope: cmd.scope,
                sourceCommandId: cmd.sourceCommandId,
              });
            }}
          >
            <span>Edit…</span>
          </button>
          {rowMenu.cmd.scope !== "session" && paneData.sessionId && (
            <button
              type="button"
              className="atlas-menu-item"
              onClick={() => {
                const cmd = rowMenu.cmd;
                setRowMenu(null);
                void handleMoveScope(cmd, "session");
              }}
            >
              <span>Move to This Session</span>
            </button>
          )}
          {rowMenu.cmd.scope !== "section" && sectionId && (
            <button
              type="button"
              className="atlas-menu-item"
              onClick={() => {
                const cmd = rowMenu.cmd;
                setRowMenu(null);
                void handleMoveScope(cmd, "section");
              }}
            >
              <span>Move to Section</span>
            </button>
          )}
          {rowMenu.cmd.scope !== "all" && (
            <button
              type="button"
              className="atlas-menu-item"
              onClick={() => {
                const cmd = rowMenu.cmd;
                setRowMenu(null);
                void handleMoveScope(cmd, "all");
              }}
            >
              <span>Move to All</span>
            </button>
          )}
          <button
            type="button"
            className="atlas-menu-item"
            onClick={() => {
              const text = rowMenu.cmd.text;
              setRowMenu(null);
              void navigator.clipboard?.writeText(text);
            }}
          >
            <span>Copy Text</span>
          </button>
          <div className="atlas-menu-sep" />
          <button
            type="button"
            className="atlas-menu-item atlas-menu-danger"
            onClick={() => {
              const cmd = rowMenu.cmd;
              setRowMenu(null);
              void handleDeleteSaved(cmd);
            }}
          >
            <span>Delete</span>
          </button>
        </div>
      )}
    </div>
  );
}
