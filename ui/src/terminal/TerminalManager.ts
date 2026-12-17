import { Terminal, type IDisposable, type ITheme } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import {
  DEFAULT_MOUSE_PREFERENCES,
  selectionBuffer,
  type MousePreferences,
  type PasteSourceMode,
} from "./MousePreferences";
import { isMultilinePaste } from "./PasteEncoder";
import {
  MOUSE_RESET_SEQUENCE,
  osc52Action,
  parseOsc52,
  splitMouseModes,
} from "../settings/settingsModel";
import {
  tauriPtyTransport,
  type PaneSpawnRequest,
  type PtyTransport,
} from "./PtyClient";
import { AckCoalescer, type PtyFrame } from "./PtyProtocol";
import {
  ATLAS_DARK_THEME,
  ATLAS_LIGHT_THEME,
  resolveTerminalTheme,
  type ThemeMode,
} from "./TerminalThemes";
import { MAX_WEBGL_CONTEXTS, WebglContextPool } from "./WebglContextPool";

export {
  ATLAS_DARK_THEME,
  ATLAS_LIGHT_THEME,
  MAX_WEBGL_CONTEXTS,
  WebglContextPool,
};
export type { ThemeMode };

export type PaneLifecycleStatus =
  | "idle"
  | "starting"
  | "running"
  | "exited"
  | "error";

export interface PaneRuntimeState {
  paneId: string;
  status: PaneLifecycleStatus;
  title: string;
  shell: string | null;
  shellLabel: string | null;
  cwd: string | null;
  pid: number | null;
  cols: number;
  rows: number;
  exitCode: number | null;
  error: string | null;
}

export interface EnsureSessionOptions {
  shell?: string;
  args?: string[];
  shellLabel?: string;
  cwd?: string;
  env?: Record<string, string>;
}

export interface MultilinePasteHandler {
  (paneId: string, text: string): void;
}

export interface ClipboardWriteRequestHandler {
  (paneId: string, text: string): void;
}

export interface TerminalFontOptions {
  fontFamily: string;
  fontSize: number;
}

export const DEFAULT_FONT_OPTIONS: TerminalFontOptions = {
  fontFamily: '"Cascadia Mono", Consolas, monospace',
  fontSize: 13,
};

export interface PaneTerminalEntry {
  paneId: string;
  terminal: Terminal;
  fitAddon: FitAddon;
  searchAddon: SearchAddon;
  webLinksAddon: WebLinksAddon;
  webglAddon: WebglAddon | null;
  hostElement: HTMLDivElement;
  mountedContainer: HTMLElement | null;
  resizeObserver: ResizeObserver | null;
  ackCoalescer: AckCoalescer;
  state: PaneRuntimeState;
  listeners: Set<(state: PaneRuntimeState) => void>;
  disposables: IDisposable[];
  lastNotifiedSize: { cols: number; rows: number } | null;
  lastAutoCopied: string;
  lastOptions: EnsureSessionOptions;
  sessionGeneration: number;
}

function defaultPaneState(paneId: string, cols: number, rows: number): PaneRuntimeState {
  return {
    paneId,
    status: "idle",
    title: "Terminal",
    shell: null,
    shellLabel: null,
    cwd: null,
    pid: null,
    cols,
    rows,
    exitCode: null,
    error: null,
  };
}

/**
 * Owns xterm.js instances and ConPTY session bindings outside React component
 * state so moving panes across tabs, splits, and grid slots never tears down a
 * live terminal or spawns duplicate shells under StrictMode.
 */
export class TerminalManager {
  private readonly entries = new Map<string, PaneTerminalEntry>();
  private readonly webglPool = new WebglContextPool(MAX_WEBGL_CONTEXTS);
  private readonly transport: PtyTransport;
  private themeMode: ThemeMode = "dark";
  /** Explicit palette from `settingsStore.applyConfig`; `null` follows `themeMode`. */
  private terminalTheme: ITheme | null = null;
  private fontOptions: TerminalFontOptions = { ...DEFAULT_FONT_OPTIONS };
  private mousePrefs: MousePreferences = { ...DEFAULT_MOUSE_PREFERENCES };
  private onOutputCallback: ((paneId: string) => void) | null = null;
  private onTitleCallback: ((paneId: string, title: string) => void) | null = null;
  private onMultilinePasteCallback: MultilinePasteHandler | null = null;
  private onClipboardWriteRequestCallback: ClipboardWriteRequestHandler | null = null;

  constructor(transport: PtyTransport = tauriPtyTransport) {
    this.transport = transport;
  }

  setHooks(hooks: {
    onOutput?: (paneId: string) => void;
    onTitleChange?: (paneId: string, title: string) => void;
    onMultilinePaste?: MultilinePasteHandler;
    onClipboardWriteRequest?: ClipboardWriteRequestHandler;
  }): void {
    this.onOutputCallback = hooks.onOutput ?? null;
    this.onTitleCallback = hooks.onTitleChange ?? null;
    this.onMultilinePasteCallback = hooks.onMultilinePaste ?? null;
    this.onClipboardWriteRequestCallback = hooks.onClipboardWriteRequest ?? null;
  }

  getMousePreferences(): MousePreferences {
    return this.mousePrefs;
  }

  setMousePreferences(next: Partial<MousePreferences>): void {
    const wasReporting = this.mousePrefs.reportMouseToApps;
    this.mousePrefs = { ...this.mousePrefs, ...next };
    if (wasReporting && !this.mousePrefs.reportMouseToApps) {
      // Turn off any mouse tracking an app already enabled.
      for (const entry of this.entries.values()) {
        entry.terminal.write(MOUSE_RESET_SEQUENCE);
      }
    }
  }

  getThemeMode(): ThemeMode {
    return this.themeMode;
  }

  setThemeMode(mode: ThemeMode): void {
    if (this.themeMode === mode) {
      return;
    }
    this.themeMode = mode;
    if (this.terminalTheme) {
      return;
    }
    const theme = resolveTerminalTheme(mode);
    for (const entry of this.entries.values()) {
      entry.terminal.options.theme = theme;
    }
  }

  /** Sets the palette for every terminal, current and future. */
  setTerminalTheme(theme: ITheme): void {
    this.terminalTheme = theme;
    for (const entry of this.entries.values()) {
      entry.terminal.options.theme = theme;
    }
  }

  getFontOptions(): TerminalFontOptions {
    return this.fontOptions;
  }

  /** Applies the font to every terminal and refits the mounted ones. */
  setFontOptions(next: TerminalFontOptions): void {
    if (
      next.fontFamily === this.fontOptions.fontFamily &&
      next.fontSize === this.fontOptions.fontSize
    ) {
      return;
    }
    this.fontOptions = { fontFamily: next.fontFamily, fontSize: next.fontSize };
    for (const entry of this.entries.values()) {
      entry.terminal.options.fontFamily = this.fontOptions.fontFamily;
      entry.terminal.options.fontSize = this.fontOptions.fontSize;
      this.fitAndSyncSize(entry);
    }
  }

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
      fontFamily: this.fontOptions.fontFamily,
      fontSize: this.fontOptions.fontSize,
      lineHeight: 1.2,
      cursorStyle: "block",
      cursorBlink: false,
      scrollback: 10000,
      theme: this.terminalTheme ?? resolveTerminalTheme(this.themeMode),
      allowProposedApi: true,
    });

    const fitAddon = new FitAddon();
    const searchAddon = new SearchAddon();
    const webLinksAddon = new WebLinksAddon();
    terminal.loadAddon(fitAddon);
    terminal.loadAddon(searchAddon);
    terminal.loadAddon(webLinksAddon);
    terminal.open(hostElement);

    const ackCoalescer = new AckCoalescer((bytes) => {
      void this.transport.ackPaneOutput(paneId, bytes).catch(() => {
        // Pane may have closed while an ACK was in flight.
      });
    });

    const entry: PaneTerminalEntry = {
      paneId,
      terminal,
      fitAddon,
      searchAddon,
      webLinksAddon,
      webglAddon: null,
      hostElement,
      mountedContainer: null,
      resizeObserver: null,
      ackCoalescer,
      state: defaultPaneState(paneId, terminal.cols, terminal.rows),
      listeners: new Set(),
      disposables: [],
      lastNotifiedSize: null,
      lastAutoCopied: "",
      lastOptions: {},
      sessionGeneration: 0,
    };

    // Windows keymap discipline: NEVER hijack terminal Ctrl chords (Ctrl+C/W/R/D/Z).
    // Copy = Ctrl+Shift+C, Paste = Ctrl+Shift+V, Paste Selection = Alt+Shift+V, Interrupt = Ctrl+Shift+.
    terminal.attachCustomKeyEventHandler((event) => {
      if (event.type !== "keydown") {
        return true;
      }
      if (event.ctrlKey && event.shiftKey && !event.altKey) {
        const key = event.key.toLowerCase();
        if (key === "c") {
          void this.copySelection(paneId);
          return false;
        }
        if (key === "v") {
          void this.pasteFromSource(paneId, "clipboard");
          return false;
        }
        if (event.key === "." || event.code === "Period") {
          this.sendInterrupt(paneId);
          return false;
        }
        // Let app-level Ctrl+Shift shortcuts bubble to the global keymap without sending to PTY.
        if (
          key === "t" ||
          key === "w" ||
          key === "n" ||
          key === "r" ||
          key === "enter" ||
          event.key === "Tab"
        ) {
          return false;
        }
      }
      if (event.ctrlKey && event.altKey) {
        return false;
      }
      if (event.ctrlKey && !event.altKey && event.key === "Tab") {
        return false;
      }
      if (event.altKey && !event.ctrlKey) {
        if (event.shiftKey && event.key.toLowerCase() === "v") {
          void this.pasteFromSource(paneId, "selectionBuffer");
          return false;
        }
        if (
          event.key === "ArrowLeft" ||
          event.key === "ArrowRight" ||
          event.key === "ArrowUp" ||
          event.key === "ArrowDown" ||
          (event.key >= "1" && event.key <= "9")
        ) {
          return false;
        }
      }
      return true;
    });

    entry.disposables.push(
      // Mouse reporting: xterm.js cannot turn mouse tracking off, so swallow the DECSET
      // mouse modes while "Send mouse events to applications" is off. Resets (`l`) pass.
      terminal.parser.registerCsiHandler({ prefix: "?", final: "h" }, (params) => {
        if (this.mousePrefs.reportMouseToApps) {
          return false;
        }
        const flat = params.map((p) => (Array.isArray(p) ? (p[0] ?? 0) : p));
        const { mouse, other } = splitMouseModes(flat);
        if (mouse.length === 0) {
          return false;
        }
        if (other.length > 0) {
          terminal.write(`\x1b[?${other.join(";")}h`);
        }
        return true;
      }),
      // OSC 52 clipboard: reads are never answered; writes follow the preference.
      terminal.parser.registerOscHandler(52, (data) => {
        const request = parseOsc52(data);
        if (!request || request.kind === "query") {
          return true;
        }
        switch (osc52Action(this.mousePrefs.allowAppClipboardWrite)) {
          case "write":
            void navigator.clipboard?.writeText(request.text).catch(() => {});
            break;
          case "ask":
            this.onClipboardWriteRequestCallback?.(paneId, request.text);
            break;
          case "ignore":
            break;
        }
        return true;
      }),
    );

    // Copy on select (Spec 25)
    entry.disposables.push(
      terminal.onSelectionChange(() => {
        if (this.mousePrefs.copyOnSelect === "off") {
          return;
        }
        if (!terminal.hasSelection()) {
          return;
        }
        const selected = terminal.getSelection();
        if (!selected || selected === entry.lastAutoCopied) {
          return;
        }
        entry.lastAutoCopied = selected;
        if (this.mousePrefs.copyOnSelect === "selectionBuffer") {
          selectionBuffer.write(selected);
        } else {
          void navigator.clipboard?.writeText(selected).catch(() => {});
        }
      }),
      terminal.onData((data) => {
        if (entry.state.status === "running" || entry.state.status === "starting") {
          void this.transport.writePane(paneId, data).catch(() => {
            // Write can race with process exit; exit frame updates state.
          });
        }
      }),
      terminal.onTitleChange((title) => {
        const trimmed = title.trim();
        if (trimmed && trimmed !== entry.state.title) {
          this.updateState(entry, { title: trimmed });
          this.onTitleCallback?.(paneId, trimmed);
        }
      }),
    );

    this.entries.set(paneId, entry);
    return entry;
  }

  getState(paneId: string): PaneRuntimeState {
    const entry = this.entries.get(paneId);
    if (entry) {
      return entry.state;
    }
    return defaultPaneState(paneId, 80, 24);
  }

  subscribe(
    paneId: string,
    listener: (state: PaneRuntimeState) => void,
  ): () => void {
    const entry = this.getOrCreate(paneId);
    entry.listeners.add(listener);
    listener(entry.state);
    return () => {
      entry.listeners.delete(listener);
    };
  }

  /**
   * Starts a live ConPTY process for `paneId` once. Calling again while starting
   * or running is a no-op so React StrictMode and pane reparenting never double-spawn.
   */
  async ensureSession(
    paneId: string,
    options: EnsureSessionOptions = {},
  ): Promise<void> {
    const entry = this.getOrCreate(paneId);
    if (entry.state.status === "starting" || entry.state.status === "running") {
      return;
    }
    entry.lastOptions = { ...options };

    if (!this.transport.isAvailable()) {
      this.updateState(entry, {
        status: "error",
        shellLabel: options.shellLabel ?? null,
        error: "Tauri desktop runtime not detected (run via `npm --prefix ui run tauri:dev`).",
      });
      return;
    }

    const generation = ++entry.sessionGeneration;
    this.updateState(entry, {
      status: "starting",
      shellLabel: options.shellLabel ?? entry.state.shellLabel,
      exitCode: null,
      error: null,
    });

    const cols = Math.max(2, entry.terminal.cols || 80);
    const rows = Math.max(1, entry.terminal.rows || 24);

    const request: PaneSpawnRequest = {
      paneId,
      shell: options.shell,
      args: options.args,
      cwd: options.cwd,
      cols,
      rows,
      env: options.env,
    };

    try {
      const response = await this.transport.spawnPane(request, (frame) => {
        if (entry.sessionGeneration !== generation) {
          return;
        }
        this.handleFrame(entry, frame);
      });

      if (entry.sessionGeneration !== generation) {
        return;
      }

      entry.lastNotifiedSize = { cols: response.cols, rows: response.rows };
      const label = options.shellLabel ?? shellDisplayName(response.shell);
      this.updateState(entry, {
        status: "running",
        shell: response.shell,
        shellLabel: label,
        cwd: response.cwd,
        pid: response.pid,
        cols: response.cols,
        rows: response.rows,
        title: label,
      });

      this.fitAndSyncSize(entry);
    } catch (err) {
      if (entry.sessionGeneration !== generation) {
        return;
      }
      const message = err instanceof Error ? err.message : String(err);
      this.updateState(entry, {
        status: "error",
        error: message,
      });
    }
  }

  async restartSession(
    paneId: string,
    options?: EnsureSessionOptions,
  ): Promise<void> {
    const entry = this.getOrCreate(paneId);
    const resolvedOptions = options ?? entry.lastOptions;
    entry.sessionGeneration += 1;
    entry.ackCoalescer.dispose();

    if (this.transport.isAvailable()) {
      await this.transport.closePane(paneId).catch(() => false);
    }

    entry.terminal.reset();
    entry.lastNotifiedSize = null;
    this.updateState(entry, {
      status: "idle",
      pid: null,
      exitCode: null,
      error: null,
    });

    await this.ensureSession(paneId, resolvedOptions);
    entry.terminal.focus();
  }

  mount(paneId: string, container: HTMLElement): PaneTerminalEntry {
    const entry = this.getOrCreate(paneId);
    if (entry.mountedContainer && entry.mountedContainer !== container) {
      this.disconnectResizeObserver(entry);
    }

    if (entry.hostElement.parentElement !== container) {
      container.replaceChildren(entry.hostElement);
    }
    entry.mountedContainer = container;

    this.activateWebgl(entry);
    this.fitAndSyncSize(entry);

    if (typeof ResizeObserver !== "undefined") {
      this.disconnectResizeObserver(entry);
      const observer = new ResizeObserver(() => {
        this.fitAndSyncSize(entry);
      });
      observer.observe(container);
      entry.resizeObserver = observer;
    }

    return entry;
  }

  /**
   * Detaches the DOM host element when a React component unmounts without
   * destroying the xterm.js instance or ConPTY process.
   */
  unmount(paneId: string, container: HTMLElement): void {
    const entry = this.entries.get(paneId);
    if (!entry || entry.mountedContainer !== container) {
      return;
    }
    this.disconnectResizeObserver(entry);
    if (entry.hostElement.parentElement === container) {
      entry.hostElement.remove();
    }
    entry.mountedContainer = null;
  }

  focus(paneId: string): void {
    this.entries.get(paneId)?.terminal.focus();
  }

  sendInterrupt(paneId: string): void {
    const entry = this.entries.get(paneId);
    if (!entry || entry.state.status !== "running") {
      return;
    }
    void this.transport.writePane(paneId, "\x03").catch(() => {});
  }

  hasSelection(paneId: string): boolean {
    return this.entries.get(paneId)?.terminal.hasSelection() ?? false;
  }

  getSelection(paneId: string): string {
    return this.entries.get(paneId)?.terminal.getSelection() ?? "";
  }

  selectAll(paneId: string): void {
    this.entries.get(paneId)?.terminal.selectAll();
  }

  clearScrollback(paneId: string): void {
    this.entries.get(paneId)?.terminal.clear();
  }

  async copySelection(paneId: string): Promise<boolean> {
    const entry = this.entries.get(paneId);
    if (!entry || !entry.terminal.hasSelection()) {
      return false;
    }
    const text = entry.terminal.getSelection();
    if (!text) {
      return false;
    }
    selectionBuffer.write(text);
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      return false;
    }
  }

  async pasteFromSource(paneId: string, source: PasteSourceMode): Promise<boolean> {
    if (source === "off") {
      return false;
    }
    let text = "";
    if (source === "selectionBuffer") {
      text = selectionBuffer.read();
    } else {
      try {
        text = await navigator.clipboard.readText();
      } catch {
        return false;
      }
    }
    if (!text) {
      return false;
    }
    if (
      this.mousePrefs.warnOnMultilinePaste &&
      isMultilinePaste(text) &&
      this.onMultilinePasteCallback
    ) {
      this.onMultilinePasteCallback(paneId, text);
      return true;
    }
    this.commitPaste(paneId, text);
    return true;
  }

  commitPaste(paneId: string, text: string): void {
    const entry = this.entries.get(paneId);
    if (!entry || !text) {
      return;
    }
    entry.terminal.paste(text);
    entry.terminal.focus();
  }

  handleMiddleClick(paneId: string): void {
    if (this.mousePrefs.middleClickPaste !== "off") {
      void this.pasteFromSource(paneId, this.mousePrefs.middleClickPaste);
    }
  }

  dispose(paneId: string): void {
    const entry = this.entries.get(paneId);
    if (!entry) {
      return;
    }
    entry.sessionGeneration += 1;
    this.disconnectResizeObserver(entry);
    entry.ackCoalescer.dispose();

    if (this.transport.isAvailable()) {
      void this.transport.closePane(paneId).catch(() => {});
    }

    for (const d of entry.disposables) {
      d.dispose();
    }
    entry.disposables = [];
    entry.webglAddon?.dispose();
    entry.terminal.dispose();
    entry.hostElement.remove();
    entry.listeners.clear();
    this.webglPool.remove(paneId);
    this.entries.delete(paneId);
  }

  private handleFrame(entry: PaneTerminalEntry, frame: PtyFrame): void {
    switch (frame.kind) {
      case "output": {
        const byteLength = frame.payload.byteLength;
        entry.terminal.write(frame.payload, () => {
          entry.ackCoalescer.record(byteLength);
        });
        this.onOutputCallback?.(entry.paneId);
        break;
      }
      case "title": {
        const title = frame.title.trim();
        if (title) {
          this.updateState(entry, { title });
          this.onTitleCallback?.(entry.paneId, title);
        }
        break;
      }
      case "exited": {
        entry.ackCoalescer.flush();
        this.updateState(entry, {
          status: "exited",
          exitCode: frame.exitCode,
        });
        break;
      }
      case "error": {
        entry.ackCoalescer.flush();
        this.updateState(entry, {
          status: "error",
          error: frame.message,
        });
        break;
      }
    }
  }

  private fitAndSyncSize(entry: PaneTerminalEntry): void {
    if (!entry.mountedContainer) {
      return;
    }
    if (
      entry.mountedContainer.clientWidth === 0 ||
      entry.mountedContainer.clientHeight === 0
    ) {
      return;
    }
    try {
      entry.fitAddon.fit();
    } catch {
      return;
    }

    const cols = entry.terminal.cols;
    const rows = entry.terminal.rows;
    if (cols < 2 || rows < 1) {
      return;
    }

    if (
      entry.lastNotifiedSize &&
      entry.lastNotifiedSize.cols === cols &&
      entry.lastNotifiedSize.rows === rows
    ) {
      return;
    }

    entry.lastNotifiedSize = { cols, rows };
    this.updateState(entry, { cols, rows });

    if (entry.state.status === "running" && this.transport.isAvailable()) {
      void this.transport.resizePane(entry.paneId, cols, rows).catch(() => {});
    }
  }

  private disconnectResizeObserver(entry: PaneTerminalEntry): void {
    entry.resizeObserver?.disconnect();
    entry.resizeObserver = null;
  }

  private updateState(
    entry: PaneTerminalEntry,
    patch: Partial<PaneRuntimeState>,
  ): void {
    entry.state = { ...entry.state, ...patch };
    for (const listener of entry.listeners) {
      listener(entry.state);
    }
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

function shellDisplayName(shellPath: string): string {
  const leaf = shellPath.split(/[\\/]/).pop() ?? shellPath;
  const lower = leaf.toLowerCase();
  if (lower === "pwsh.exe" || lower === "pwsh") {
    return "PowerShell 7";
  }
  if (lower === "powershell.exe" || lower === "powershell") {
    return "Windows PowerShell";
  }
  if (lower === "bash.exe" || lower === "bash") {
    return "Git Bash";
  }
  if (lower === "wsl.exe" || lower === "wsl") {
    return "WSL";
  }
  if (lower === "cmd.exe" || lower === "cmd") {
    return "Command Prompt";
  }
  return leaf;
}

export const terminalManager = new TerminalManager();
