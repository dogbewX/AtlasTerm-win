import { Terminal, type ITheme } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { MAX_WEBGL_CONTEXTS, WebglContextPool } from "./WebglContextPool";

export { MAX_WEBGL_CONTEXTS, WebglContextPool };

export const ATLAS_DARK_THEME: ITheme = {
  background: "#0d1117",
  foreground: "#e6edf3",
  cursor: "#58a6ff",
  selectionBackground: "#264f78",
};

export interface PaneTerminalEntry {
  paneId: string;
  terminal: Terminal;
  fitAddon: FitAddon;
  webglAddon: WebglAddon | null;
  hostElement: HTMLDivElement;
}

/**
 * Owns xterm.js instances outside React component state so moving panes between
 * tabs, splits, and grid slots never tears down a live ConPTY terminal.
 */
export class TerminalManager {
  private readonly entries = new Map<string, PaneTerminalEntry>();
  private readonly webglPool = new WebglContextPool(MAX_WEBGL_CONTEXTS);

  getOrCreate(paneId: string): PaneTerminalEntry {
    const existing = this.entries.get(paneId);
    if (existing) {
      return existing;
    }

    const hostElement = document.createElement("div");
    hostElement.className = "atlas-xterm-host";
    hostElement.style.width = "100%";
    hostElement.style.height = "100%";

    const terminal = new Terminal({
      fontFamily: '"Cascadia Mono", Consolas, monospace',
      fontSize: 13,
      cursorStyle: "block",
      cursorBlink: false,
      theme: ATLAS_DARK_THEME,
      allowProposedApi: true,
    });
    const fitAddon = new FitAddon();
    terminal.loadAddon(fitAddon);
    terminal.open(hostElement);

    const entry: PaneTerminalEntry = {
      paneId,
      terminal,
      fitAddon,
      webglAddon: null,
      hostElement,
    };
    this.entries.set(paneId, entry);
    return entry;
  }

  mount(paneId: string, container: HTMLElement): PaneTerminalEntry {
    const entry = this.getOrCreate(paneId);
    if (entry.hostElement.parentElement !== container) {
      container.replaceChildren(entry.hostElement);
    }
    this.activateWebgl(entry);
    entry.fitAddon.fit();
    return entry;
  }

  dispose(paneId: string): void {
    const entry = this.entries.get(paneId);
    if (!entry) {
      return;
    }
    entry.webglAddon?.dispose();
    entry.terminal.dispose();
    entry.hostElement.remove();
    this.webglPool.remove(paneId);
    this.entries.delete(paneId);
  }

  private activateWebgl(entry: PaneTerminalEntry): void {
    const evictedId = this.webglPool.touch(entry.paneId);
    if (evictedId) {
      const evicted = this.entries.get(evictedId);
      if (evicted?.webglAddon) {
        evicted.webglAddon.dispose();
        evicted.webglAddon = null;
      }
    }
    if (!entry.webglAddon) {
      try {
        const addon = new WebglAddon();
        addon.onContextLoss(() => {
          addon.dispose();
          entry.webglAddon = null;
        });
        entry.terminal.loadAddon(addon);
        entry.webglAddon = addon;
      } catch {
        // Canvas renderer remains active when WebGL is unavailable
      }
    }
  }
}
