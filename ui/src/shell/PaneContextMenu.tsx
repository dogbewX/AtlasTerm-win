import { useEffect, useState } from "react";
import { sessionClient } from "../store/SessionClient";
import { useSessionStore } from "../store/sessionStore";
import type { StopTargets } from "../store/sessionTypes";
import { selectionBuffer } from "../terminal/MousePreferences";
import { terminalManager } from "../terminal/TerminalManager";

export function PaneContextMenu() {
  const menu = useSessionStore((s) => s.contextMenu);
  const setMenu = useSessionStore((s) => s.setContextMenu);
  const openPicker = useSessionStore((s) => s.openNewSessionPicker);
  const stopPaneProcess = useSessionStore((s) => s.stopPaneProcess);
  const saveSelectionAsCommand = useSessionStore((s) => s.saveSelectionAsCommand);
  const [targets, setTargets] = useState<StopTargets | null>(null);

  useEffect(() => {
    if (!menu) {
      setTargets(null);
      return;
    }
    let cancelled = false;
    void sessionClient
      .getPaneProcesses(menu.paneId)
      .then((t) => {
        if (!cancelled) setTargets(t);
      })
      .catch(() => {
        if (!cancelled) setTargets(null);
      });

    const close = () => setMenu(null);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", onKey);
    return () => {
      cancelled = true;
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [menu, setMenu]);

  if (!menu) {
    return null;
  }

  const { paneId, x, y } = menu;
  const hasSel = terminalManager.hasSelection(paneId);
  const hasSelBuffer = selectionBuffer.hasText();
  const runtimeState = terminalManager.getState(paneId);
  const targetCount = targets?.all.length ?? 0;
  const stopHeading = targets
    ? targetCount > 1
      ? `Stop ${targets.leader.name} + ${targetCount - 1}`
      : `Stop ${targets.leader.name}`
    : "Stop Process (idle)";

  const run = (fn: () => void) => {
    setMenu(null);
    fn();
  };

  return (
    <div
      className="atlas-context-menu"
      style={{ left: x, top: y }}
      role="menu"
      onMouseDown={(e) => e.stopPropagation()}
    >
      <button
        type="button"
        className="atlas-menu-item"
        disabled={!hasSel}
        onClick={() => run(() => void terminalManager.copySelection(paneId))}
      >
        <span>Copy</span>
        <span className="atlas-menu-kbd">Ctrl+Shift+C</span>
      </button>
      <button
        type="button"
        className="atlas-menu-item"
        onClick={() =>
          run(() => void terminalManager.pasteFromSource(paneId, "clipboard"))
        }
      >
        <span>Paste</span>
        <span className="atlas-menu-kbd">Ctrl+Shift+V</span>
      </button>
      <button
        type="button"
        className="atlas-menu-item"
        disabled={!hasSelBuffer}
        onClick={() =>
          run(() =>
            void terminalManager.pasteFromSource(paneId, "selectionBuffer"),
          )
        }
      >
        <span>Paste Selection</span>
        <span className="atlas-menu-kbd">Alt+Shift+V</span>
      </button>
      <button
        type="button"
        className="atlas-menu-item"
        disabled={!hasSel}
        onClick={() => run(() => void saveSelectionAsCommand(paneId))}
      >
        <span>Save as Command…</span>
        <span className="atlas-menu-kbd">Ctrl+Shift+S</span>
      </button>
      <div className="atlas-menu-sep" />
      <div className="atlas-menu-label">{stopHeading}</div>
      <button
        type="button"
        className="atlas-menu-item"
        disabled={!targets}
        onClick={() => run(() => void stopPaneProcess(paneId, "interrupt"))}
      >
        <span>Interrupt (Ctrl+C)</span>
        <span className="atlas-menu-kbd">Ctrl+Shift+.</span>
      </button>
      <button
        type="button"
        className="atlas-menu-item"
        disabled={!targets}
        onClick={() => run(() => void stopPaneProcess(paneId, "terminate"))}
      >
        <span>Terminate</span>
      </button>
      <button
        type="button"
        className="atlas-menu-item atlas-menu-danger"
        disabled={!targets}
        onClick={() => run(() => void stopPaneProcess(paneId, "kill"))}
      >
        <span>Force Kill</span>
      </button>
      <div className="atlas-menu-sep" />
      <button
        type="button"
        className="atlas-menu-item"
        onClick={() =>
          run(() =>
            openPicker({
              kind: "split",
              paneId,
              axis: "horizontal",
              defaultCwd: runtimeState.cwd ?? undefined,
            }),
          )
        }
      >
        <span>Split Right…</span>
      </button>
      <button
        type="button"
        className="atlas-menu-item"
        onClick={() =>
          run(() =>
            openPicker({
              kind: "split",
              paneId,
              axis: "vertical",
              defaultCwd: runtimeState.cwd ?? undefined,
            }),
          )
        }
      >
        <span>Split Down…</span>
      </button>
      <div className="atlas-menu-sep" />
      <button
        type="button"
        className="atlas-menu-item"
        onClick={() => run(() => terminalManager.selectAll(paneId))}
      >
        <span>Select All</span>
      </button>
      <button
        type="button"
        className="atlas-menu-item"
        onClick={() => run(() => terminalManager.clearScrollback(paneId))}
      >
        <span>Clear Scrollback</span>
      </button>
    </div>
  );
}
