import { useEffect, useMemo, useRef } from "react";
import { useSessionStore } from "../store/sessionStore";
import { tauriPtyTransport } from "../terminal/PtyClient";
import { terminalManager, type EnsureSessionOptions } from "../terminal/TerminalManager";

export interface TerminalPaneProps {
  paneId: string;
  shell?: string | null;
  shellArgs?: string[];
  shellLabel?: string | null;
  cwd?: string;
  focused?: boolean;
  onFocus?: () => void;
  onContextMenu?: (x: number, y: number) => void;
}

/**
 * Thin React host for an xterm.js terminal managed outside React state by
 * TerminalManager. Moving panes across tabs, splits, or grid slots reparents
 * the host element without disrupting the live ConPTY process.
 */
export function TerminalPane({
  paneId,
  shell,
  shellArgs,
  shellLabel,
  cwd,
  focused = false,
  onFocus,
  onContextMenu,
}: TerminalPaneProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const argsKey = shellArgs?.join("\0") ?? "";

  const sessionOptions = useMemo<EnsureSessionOptions>(
    () => ({
      shell: shell ?? undefined,
      args: shellArgs && shellArgs.length > 0 ? shellArgs : undefined,
      shellLabel: shellLabel ?? undefined,
      cwd,
    }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [shell, argsKey, shellLabel, cwd],
  );

  useEffect(() => {
    const container = containerRef.current;
    if (!container) {
      return;
    }

    terminalManager.mount(paneId, container);
    void terminalManager.ensureSession(paneId, sessionOptions).then(() => {
      const pending = useSessionStore.getState().consumePendingAutoCommand(paneId);
      if (pending && tauriPtyTransport.isAvailable()) {
        setTimeout(() => {
          void tauriPtyTransport.writePane(paneId, `${pending.command}\r`);
          if (pending.initialPrompt) {
            setTimeout(() => {
              void tauriPtyTransport.writePane(paneId, `${pending.initialPrompt}\r`);
            }, 1500);
          }
        }, 450);
      }
    });

    return () => {
      terminalManager.unmount(paneId, container);
    };
  }, [paneId, sessionOptions]);

  useEffect(() => {
    if (focused) {
      terminalManager.focus(paneId);
    }
  }, [focused, paneId]);

  return (
    <div
      ref={containerRef}
      className="atlas-terminal-container"
      onMouseDown={(event) => {
        onFocus?.();
        if (event.button === 1) {
          event.preventDefault();
          terminalManager.handleMiddleClick(paneId);
        } else {
          terminalManager.focus(paneId);
        }
      }}
      onContextMenu={(event) => {
        if (terminalManager.getMousePreferences().rightClick === "paste") {
          event.preventDefault();
          onFocus?.();
          void terminalManager.pasteFromSource(paneId, "clipboard");
          return;
        }
        if (!onContextMenu) {
          return;
        }
        event.preventDefault();
        onFocus?.();
        onContextMenu(event.clientX, event.clientY);
      }}
    />
  );
}
