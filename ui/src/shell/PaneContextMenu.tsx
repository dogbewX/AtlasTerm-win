import { useEffect } from "react";
import { useSessionStore } from "../store/sessionStore";
import { selectionBuffer } from "../terminal/MousePreferences";
import { terminalManager } from "../terminal/TerminalManager";

export function PaneContextMenu() {
  const menu = useSessionStore((s) => s.contextMenu);
  const setMenu = useSessionStore((s) => s.setContextMenu);
  const openPicker = useSessionStore((s) => s.openNewSessionPicker);

  useEffect(() => {
    if (!menu) {
      return;
    }
    const close = () => setMenu(null);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", onKey);
    return () => {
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
        disabled={runtimeState.status !== "running"}
        onClick={() => run(() => terminalManager.sendInterrupt(paneId))}
      >
        <span>Interrupt Process</span>
        <span className="atlas-menu-kbd">Ctrl+Shift+.</span>
      </button>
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
