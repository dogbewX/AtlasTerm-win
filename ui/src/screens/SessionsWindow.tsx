import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useMemo, useState } from "react";
import { IconSearch, IconTerminal } from "../design/AtlasIcons";
import { StatusDot } from "../design/AtlasPrimitives";
import { sessionClient } from "../store/SessionClient";
import {
  formatDuration,
  formatRelativeTime,
  isSessionResumable,
  pathLeaf,
  sessionRecordDisplayTitle,
  type PickSlotTarget,
  type SessionRecord,
  type SessionsWindowParams,
  type ShellCommandWithSession,
} from "../store/sessionTypes";
import { isTauriRuntime } from "../terminal/PtyClient";
import { terminalManager } from "../terminal/TerminalManager";

type WindowTab = "sessions" | "commands";
type ScopeFilter = "open" | "today" | "7d" | "30d" | "all";
type SortColumn = "agent" | "title" | "workspace" | "branch" | "started" | "active" | "state";

function parseInitialParams(): {
  tab: WindowTab;
  search: string;
  pickTarget: PickSlotTarget | null;
  sessionId: string | null;
} {
  const qs = new URLSearchParams(window.location.search);
  const tab: WindowTab = qs.get("tab") === "commands" ? "commands" : "sessions";
  const search = qs.get("search") ?? "";
  const sectionId = qs.get("pickSectionId");
  const tabId = qs.get("pickTabId");
  const slotRaw = qs.get("pickSlot");
  const pickTarget =
    sectionId && tabId && slotRaw !== null && Number.isFinite(Number(slotRaw))
      ? { sectionId, tabId, slot: Number(slotRaw) }
      : null;
  return { tab, search, pickTarget, sessionId: qs.get("sessionId") || null };
}

function scopeSinceSeconds(scope: ScopeFilter): number | undefined {
  const nowSec = Date.now() / 1000;
  if (scope === "today") {
    const start = new Date();
    start.setHours(0, 0, 0, 0);
    return start.getTime() / 1000;
  }
  if (scope === "7d") return nowSec - 7 * 86400;
  if (scope === "30d") return nowSec - 30 * 86400;
  return undefined;
}

export function SessionsWindow() {
  const initial = useMemo(parseInitialParams, []);
  const [theme, setTheme] = useState(() => terminalManager.getThemeMode());
  const [activeTab, setActiveTab] = useState<WindowTab>(initial.tab);
  const [pickTarget, setPickTarget] = useState<PickSlotTarget | null>(initial.pickTarget);
  const [banner, setBanner] = useState<string | null>(null);

  // Sessions tab filters
  const [search, setSearch] = useState(initial.search);
  const [agentFilter, setAgentFilter] = useState("all");
  const [workspaceFilter, setWorkspaceFilter] = useState("all");
  const [scope, setScope] = useState<ScopeFilter>("7d");
  const [onlyResumable, setOnlyResumable] = useState(Boolean(initial.pickTarget));
  const [sortCol, setSortCol] = useState<SortColumn>("active");
  const [sortAsc, setSortAsc] = useState(false);

  const [sessions, setSessions] = useState<SessionRecord[]>([]);
  const [selectedSessionId, setSelectedSessionId] = useState<string | null>(null);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");

  // Commands tab state
  const [commandSearch, setCommandSearch] = useState(
    initial.tab === "commands" ? initial.search : "",
  );
  const [commandSessionId, setCommandSessionId] = useState<string | null>(
    initial.sessionId,
  );
  const [commands, setCommands] = useState<ShellCommandWithSession[]>([]);
  const [selectedCommandId, setSelectedCommandId] = useState<number | null>(null);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    document.title = pickTarget
      ? `AtlasTerm — Pick Session for Slot ${pickTarget.slot + 1}`
      : "AtlasTerm — Sessions";
  }, [theme, pickTarget]);

  const loadSessions = useCallback(async () => {
    const query = {
      kinds: agentFilter !== "all" ? [agentFilter] : undefined,
      workspaceRoot: workspaceFilter !== "all" ? workspaceFilter : undefined,
      since: scopeSinceSeconds(scope),
      text: search.trim() || undefined,
      onlyOpen: scope === "open",
      onlyResumable,
      limit: 300,
    };
    const rows = await sessionClient.listRegistrySessions(query);
    setSessions(rows);
  }, [agentFilter, workspaceFilter, scope, search, onlyResumable]);

  const loadCommands = useCallback(async () => {
    const rows = await sessionClient.searchCommands(
      commandSearch,
      250,
      commandSessionId,
    );
    setCommands(rows);
  }, [commandSearch, commandSessionId]);

  useEffect(() => {
    void loadSessions();
  }, [loadSessions]);

  useEffect(() => {
    if (activeTab === "commands") {
      void loadCommands();
    }
  }, [activeTab, loadCommands]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const unlistenReg = listen("registry-changed", () => {
      void loadSessions();
      if (activeTab === "commands") {
        void loadCommands();
      }
    });
    const unlistenTheme = listen<string>("theme-changed", (event) => {
      if (event.payload === "light" || event.payload === "dark") {
        setTheme(event.payload);
      }
    });
    const unlistenParams = listen<SessionsWindowParams>(
      "sessions-window-params",
      (event) => {
        const p = event.payload;
        if (p.tab === "commands" || p.tab === "sessions") {
          setActiveTab(p.tab);
        }
        if (p.tab === "commands") setCommandSessionId(p.sessionId ?? null);
        if (p.search !== undefined) {
          if (p.tab === "commands") setCommandSearch(p.search);
          else setSearch(p.search);
        }
        if (p.pickTarget !== undefined) {
          setPickTarget(p.pickTarget ?? null);
          if (p.pickTarget) {
            setActiveTab("sessions");
            setOnlyResumable(true);
          }
        }
      },
    );
    return () => {
      void unlistenReg.then((fn) => fn());
      void unlistenTheme.then((fn) => fn());
      void unlistenParams.then((fn) => fn());
    };
  }, [activeTab, loadSessions, loadCommands]);

  // Escape cancels pick mode
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && pickTarget) {
        setPickTarget(null);
        if (isTauriRuntime()) {
          void getCurrentWindow().close();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [pickTarget]);

  const knownKinds = useMemo(() => {
    const set = new Set<string>(["shell"]);
    for (const s of sessions) set.add(s.agentKind);
    return Array.from(set).sort();
  }, [sessions]);

  const knownWorkspaces = useMemo(() => {
    const map = new Map<string, string>();
    for (const s of sessions) {
      if (s.workspaceRoot) {
        map.set(s.workspaceRoot, s.workspaceName || pathLeaf(s.workspaceRoot));
      }
    }
    return Array.from(map.entries());
  }, [sessions]);

  const sortedSessions = useMemo(() => {
    const copy = [...sessions];
    const dir = sortAsc ? 1 : -1;
    copy.sort((a, b) => {
      // Open sessions always sort first
      const openDiff = (a.endedAt === null ? 0 : 1) - (b.endedAt === null ? 0 : 1);
      if (openDiff !== 0) return openDiff;
      switch (sortCol) {
        case "agent":
          return a.agentKind.localeCompare(b.agentKind) * dir;
        case "title":
          return (
            sessionRecordDisplayTitle(a).localeCompare(sessionRecordDisplayTitle(b)) *
            dir
          );
        case "workspace":
          return a.workspaceName.localeCompare(b.workspaceName) * dir;
        case "branch":
          return (a.branchLast ?? "").localeCompare(b.branchLast ?? "") * dir;
        case "started":
          return (a.startedAt - b.startedAt) * dir;
        case "state":
          return a.lastState.localeCompare(b.lastState) * dir;
        case "active":
        default:
          return (a.lastActiveAt - b.lastActiveAt) * dir;
      }
    });
    return copy;
  }, [sessions, sortCol, sortAsc]);

  const selectedSession =
    sortedSessions.find((s) => s.id === selectedSessionId) ??
    sortedSessions[0] ??
    null;

  const selectedCommand =
    commands.find((c) => c.id === selectedCommandId) ?? commands[0] ?? null;

  const toggleSort = (col: SortColumn) => {
    if (sortCol === col) setSortAsc(!sortAsc);
    else {
      setSortCol(col);
      setSortAsc(col === "title" || col === "agent" || col === "workspace");
    }
  };

  const handleResume = async (record: SessionRecord) => {
    const canPick = record.endedAt === null || isSessionResumable(record);
    if (!canPick) {
      setBanner(
        `Cannot resume ${record.agentKind} — no session id captured yet.`,
      );
      return;
    }
    try {
      const res = await sessionClient.resumeRegistrySession(record.id, pickTarget);
      if (res.target.kind === "missingRoot") {
        setBanner(`Folder no longer exists: ${res.target.root}`);
        return;
      }
      setBanner(null);
      if (pickTarget && isTauriRuntime()) {
        void getCurrentWindow().close();
      }
    } catch (err) {
      setBanner(err instanceof Error ? err.message : String(err));
    }
  };

  const handleForget = async (record: SessionRecord) => {
    if (!window.confirm(`Forget session "${sessionRecordDisplayTitle(record)}" and its command log?`)) {
      return;
    }
    await sessionClient.forgetRegistrySession(record.id);
    void loadSessions();
  };

  const commitRename = async () => {
    if (!renamingId || !renameDraft.trim()) {
      setRenamingId(null);
      return;
    }
    await sessionClient.renameRegistrySession(renamingId, renameDraft.trim());
    setRenamingId(null);
    void loadSessions();
  };

  return (
    <div className="atlas-shell atlas-sessions-win">
      <header className="atlas-toolbar">
        <div className="atlas-toolbar-left">
          <div className="atlas-control-group" role="tablist">
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "sessions"}
              className={`atlas-placement-btn${
                activeTab === "sessions" ? " is-active" : ""
              }`}
              onClick={() => setActiveTab("sessions")}
            >
              Sessions
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "commands"}
              className={`atlas-placement-btn${
                activeTab === "commands" ? " is-active" : ""
              }`}
              onClick={() => setActiveTab("commands")}
            >
              Commands
            </button>
          </div>
          {pickTarget && (
            <span className="atlas-pick-badge">
              Picking for layout slot {pickTarget.slot + 1} · Esc cancels
            </span>
          )}
        </div>

        <div className="atlas-toolbar-actions">
          {pickTarget && (
            <button
              type="button"
              className="atlas-btn"
              onClick={() => {
                setPickTarget(null);
                if (isTauriRuntime()) void getCurrentWindow().close();
              }}
            >
              Cancel Pick
            </button>
          )}
        </div>
      </header>

      {banner && (
        <div className="atlas-sessions-banner">
          <span>{banner}</span>
          <button
            type="button"
            className="atlas-link-btn"
            onClick={() => setBanner(null)}
          >
            Dismiss
          </button>
        </div>
      )}

      {activeTab === "sessions" ? (
        <div className="atlas-sessions-body">
          <div className="atlas-sessions-filters">
            <div className="atlas-search-wrap atlas-sessions-search">
              <IconSearch size={12} />
              <input
                type="text"
                className="atlas-search-input"
                placeholder="Search title, summary, folder, or session id…"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
              />
            </div>

            <select
              className="atlas-slot-select"
              value={agentFilter}
              onChange={(e) => setAgentFilter(e.target.value)}
            >
              <option value="all">Agent: All</option>
              {knownKinds.map((k) => (
                <option key={k} value={k}>
                  {k === "shell" ? "Shell" : k}
                </option>
              ))}
            </select>

            <select
              className="atlas-slot-select"
              value={workspaceFilter}
              onChange={(e) => setWorkspaceFilter(e.target.value)}
            >
              <option value="all">Workspace: All</option>
              {knownWorkspaces.map(([root, name]) => (
                <option key={root} value={root}>
                  {name}
                </option>
              ))}
            </select>

            <div className="atlas-control-group" role="group" aria-label="Scope">
              {(["open", "today", "7d", "30d", "all"] as ScopeFilter[]).map((s) => (
                <button
                  key={s}
                  type="button"
                  className={`atlas-placement-btn${scope === s ? " is-active" : ""}`}
                  onClick={() => setScope(s)}
                >
                  {s === "open"
                    ? "Open"
                    : s === "today"
                      ? "Today"
                      : s === "7d"
                        ? "7d"
                        : s === "30d"
                          ? "30d"
                          : "All"}
                </button>
              ))}
            </div>

            <label className="atlas-checkbox-label">
              <input
                type="checkbox"
                checked={onlyResumable}
                onChange={(e) => setOnlyResumable(e.target.checked)}
              />
              <span>Resumable only</span>
            </label>
          </div>

          <div className="atlas-table-wrap">
            {sortedSessions.length === 0 ? (
              <div className="atlas-inspector-empty">
                <div className="atlas-inspector-empty-title">No sessions found</div>
                <div className="atlas-inspector-empty-sub">
                  Sessions you start in AtlasTerm show up here.
                </div>
              </div>
            ) : (
              <table className="atlas-table">
                <thead>
                  <tr>
                    <th onClick={() => toggleSort("agent")}>Agent</th>
                    <th onClick={() => toggleSort("title")}>Title</th>
                    <th onClick={() => toggleSort("workspace")}>Workspace</th>
                    <th onClick={() => toggleSort("branch")}>Branch</th>
                    <th onClick={() => toggleSort("started")}>Started</th>
                    <th onClick={() => toggleSort("active")}>Last Active</th>
                    <th onClick={() => toggleSort("state")}>State</th>
                    <th>Resume</th>
                  </tr>
                </thead>
                <tbody>
                  {sortedSessions.map((row) => {
                    const isOpen = row.endedAt === null;
                    const resumable = isSessionResumable(row);
                    const dimmed = Boolean(pickTarget && !isOpen && !resumable);
                    const selected = selectedSession?.id === row.id;
                    return (
                      <tr
                        key={row.id}
                        className={`${selected ? "is-selected" : ""}${
                          dimmed ? " is-dimmed" : ""
                        }`}
                        onClick={() => setSelectedSessionId(row.id)}
                        onDoubleClick={() => void handleResume(row)}
                      >
                        <td>
                          <span className="atlas-table-agent">
                            {row.agentKind === "shell" ? (
                              <IconTerminal size={12} />
                            ) : (
                              <StatusDot status={isOpen ? row.lastState : "idle"} />
                            )}
                            <span>{row.agentKind === "shell" ? "Shell" : row.agentKind}</span>
                          </span>
                        </td>
                        <td className="atlas-table-title">
                          {renamingId === row.id ? (
                            <input
                              type="text"
                              className="atlas-inline-input"
                              value={renameDraft}
                              autoFocus
                              onClick={(e) => e.stopPropagation()}
                              onChange={(e) => setRenameDraft(e.target.value)}
                              onBlur={() => void commitRename()}
                              onKeyDown={(e) => {
                                if (e.key === "Enter") void commitRename();
                                if (e.key === "Escape") setRenamingId(null);
                              }}
                            />
                          ) : (
                            sessionRecordDisplayTitle(row)
                          )}
                        </td>
                        <td>{row.workspaceName || pathLeaf(row.workspaceRoot)}</td>
                        <td className="atlas-mono">{row.branchLast ?? "—"}</td>
                        <td title={new Date(row.startedAt * 1000).toLocaleString()}>
                          {formatRelativeTime(row.startedAt)}
                        </td>
                        <td title={new Date(row.lastActiveAt * 1000).toLocaleString()}>
                          {isOpen ? "open" : formatRelativeTime(row.lastActiveAt)}
                        </td>
                        <td>{isOpen ? row.lastState : row.endReason ?? "ended"}</td>
                        <td>{isOpen ? "open" : resumable ? "yes" : "—"}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            )}
          </div>

          {selectedSession && (
            <div className="atlas-sessions-detail">
              <div className="atlas-sessions-detail-grid">
                <div>
                  <span className="atlas-field-row-label">CWD</span>
                  <div className="atlas-field-row-value atlas-mono">
                    {selectedSession.cwd || selectedSession.workspaceRoot}
                  </div>
                </div>
                <div>
                  <span className="atlas-field-row-label">Session ID</span>
                  <div className="atlas-field-row-value atlas-mono">
                    {selectedSession.sessionRef ?? selectedSession.id}
                  </div>
                </div>
                <div>
                  <span className="atlas-field-row-label">Launch Command</span>
                  <div className="atlas-field-row-value atlas-mono">
                    {selectedSession.launchCommand.join(" ") || "—"}
                  </div>
                </div>
                <div>
                  <span className="atlas-field-row-label">Resume Command</span>
                  <div className="atlas-field-row-value atlas-mono">
                    {selectedSession.agentKind === "shell"
                      ? `Open shell in ${selectedSession.cwd}`
                      : selectedSession.resumeCommand?.join(" ") ??
                        `no resume template for ${selectedSession.agentKind}`}
                  </div>
                </div>
              </div>
              <div className="atlas-sessions-detail-actions">
                <button
                  type="button"
                  className="atlas-btn atlas-btn-primary"
                  disabled={
                    selectedSession.endedAt !== null &&
                    !isSessionResumable(selectedSession)
                  }
                  onClick={() => void handleResume(selectedSession)}
                >
                  {pickTarget
                    ? "Place in Slot"
                    : selectedSession.endedAt === null
                      ? "Focus Pane"
                      : "Resume"}
                </button>
                <button
                  type="button"
                  className="atlas-btn"
                  onClick={() => {
                    setRenamingId(selectedSession.id);
                    setRenameDraft(sessionRecordDisplayTitle(selectedSession));
                  }}
                >
                  Rename
                </button>
                {selectedSession.resumeCommand && (
                  <button
                    type="button"
                    className="atlas-btn"
                    onClick={() =>
                      void navigator.clipboard?.writeText(
                        selectedSession.resumeCommand!.join(" "),
                      )
                    }
                  >
                    Copy Resume
                  </button>
                )}
                <button
                  type="button"
                  className="atlas-btn atlas-btn-danger"
                  onClick={() => void handleForget(selectedSession)}
                >
                  Forget
                </button>
              </div>
            </div>
          )}
        </div>
      ) : (
        <div className="atlas-sessions-body">
          <div className="atlas-sessions-filters">
            <div className="atlas-search-wrap atlas-sessions-search">
              <IconSearch size={12} />
              <input
                type="text"
                className="atlas-search-input"
                placeholder="Search commands and captured output across all sessions…"
                value={commandSearch}
                onChange={(e) => setCommandSearch(e.target.value)}
              />
            </div>
            {commandSessionId && (
              <span className="atlas-cmd-chip atlas-filter-chip">
                Session{" "}
                {sessions.find((x) => x.id === commandSessionId)?.title ||
                  commandSessionId.slice(0, 8)}
                <button
                  type="button"
                  className="atlas-filter-chip-x"
                  title="Clear session filter"
                  aria-label="Clear session filter"
                  onClick={() => setCommandSessionId(null)}
                >
                  ×
                </button>
              </span>
            )}
          </div>

          <div className="atlas-table-wrap">
            {commands.length === 0 ? (
              <div className="atlas-inspector-empty">
                <div className="atlas-inspector-empty-title">No commands logged</div>
                <div className="atlas-inspector-empty-sub">
                  Commands run in PowerShell or Git Bash are logged here automatically.
                </div>
              </div>
            ) : (
              <table className="atlas-table">
                <thead>
                  <tr>
                    <th>Time</th>
                    <th>Session</th>
                    <th>CWD</th>
                    <th>Command</th>
                    <th>Exit</th>
                    <th>Duration</th>
                  </tr>
                </thead>
                <tbody>
                  {commands.map((cmd) => {
                    const dur =
                      cmd.endedAt !== null ? cmd.endedAt - cmd.startedAt : null;
                    const selected = selectedCommand?.id === cmd.id;
                    return (
                      <tr
                        key={cmd.id}
                        className={selected ? "is-selected" : ""}
                        onClick={() => setSelectedCommandId(cmd.id)}
                      >
                        <td title={new Date(cmd.startedAt * 1000).toLocaleString()}>
                          {formatRelativeTime(cmd.startedAt)}
                        </td>
                        <td>
                          {cmd.sessionTitle ??
                            cmd.workspaceName ??
                            cmd.sessionId.slice(0, 8)}
                        </td>
                        <td className="atlas-mono" title={cmd.cwd}>
                          {pathLeaf(cmd.cwd)}
                        </td>
                        <td className="atlas-mono atlas-table-title">{cmd.command}</td>
                        <td>
                          <span className="atlas-table-agent">
                            <StatusDot
                              status={
                                cmd.endedAt === null
                                  ? "working"
                                  : cmd.exitCode === null || cmd.exitCode === 0
                                    ? "done"
                                    : "blocked"
                              }
                            />
                            <span className="atlas-mono">
                              {cmd.exitCode !== null ? cmd.exitCode : "…"}
                            </span>
                          </span>
                        </td>
                        <td className="atlas-mono">{formatDuration(dur)}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            )}
          </div>

          {selectedCommand && (
            <div className="atlas-sessions-output-pane">
              <div className="atlas-history-meta">
                <span className="atlas-mono">{selectedCommand.command}</span>
                <span>·</span>
                <span className="atlas-mono">{selectedCommand.cwd || "—"}</span>
                {selectedCommand.truncated && (
                  <span className="atlas-history-truncated">
                    truncated ({Math.round(selectedCommand.outputBytes / 1024)} KB total)
                  </span>
                )}
              </div>
              <pre className="atlas-history-output atlas-mono atlas-sessions-output-pre">
                {selectedCommand.output?.trim()
                  ? selectedCommand.output
                  : "(no captured output)"}
              </pre>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
