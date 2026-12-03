import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { decodePtyFrame, type PtyFrame } from "./PtyProtocol";

export type ShellKind =
  | "powerShell7"
  | "windowsPowerShell"
  | "gitBash"
  | "wsl"
  | "cmd"
  | "custom";

export interface ShellProfile {
  id: string;
  name: string;
  kind: ShellKind;
  executable: string;
  args: string[];
  isDefault: boolean;
}

export interface BootstrapInfo {
  appName: string;
  version: string;
  defaultShell: string;
  defaultCwd: string;
  dataDir: string;
  pipePath: string;
  manifestCount: number;
  availableShells: ShellProfile[];
}

export interface PaneSpawnRequest {
  paneId?: string;
  shell?: string;
  args?: string[];
  cwd?: string;
  cols: number;
  rows: number;
  env?: Record<string, string>;
}

export interface PaneSpawnResponse {
  paneId: string;
  pid: number | null;
  shell: string;
  cwd: string;
  cols: number;
  rows: number;
}

export interface PtyTransport {
  isAvailable(): boolean;
  getBootstrapInfo(): Promise<BootstrapInfo>;
  listShells(): Promise<ShellProfile[]>;
  spawnPane(
    request: PaneSpawnRequest,
    onFrame: (frame: PtyFrame) => void,
  ): Promise<PaneSpawnResponse>;
  writePane(paneId: string, data: string): Promise<void>;
  resizePane(paneId: string, cols: number, rows: number): Promise<void>;
  ackPaneOutput(paneId: string, bytes: number): Promise<void>;
  closePane(paneId: string): Promise<boolean>;
  readPaneScreen(paneId: string, lastLines?: number): Promise<string[]>;
}

export function isTauriRuntime(): boolean {
  return isTauri();
}

export const tauriPtyTransport: PtyTransport = {
  isAvailable(): boolean {
    return isTauriRuntime();
  },

  getBootstrapInfo(): Promise<BootstrapInfo> {
    return invoke<BootstrapInfo>("get_bootstrap_info");
  },

  listShells(): Promise<ShellProfile[]> {
    return invoke<ShellProfile[]>("shells_list");
  },

  spawnPane(
    request: PaneSpawnRequest,
    onFrame: (frame: PtyFrame) => void,
  ): Promise<PaneSpawnResponse> {
    const channel = new Channel<ArrayBuffer>();
    channel.onmessage = (raw) => {
      const decoded = decodePtyFrame(raw);
      if (decoded) {
        onFrame(decoded);
      }
    };
    return invoke<PaneSpawnResponse>("pane_spawn", {
      request,
      onEvent: channel,
    });
  },

  writePane(paneId: string, data: string): Promise<void> {
    return invoke<void>("pane_write", { paneId, data });
  },

  resizePane(paneId: string, cols: number, rows: number): Promise<void> {
    return invoke<void>("pane_resize", { paneId, cols, rows });
  },

  ackPaneOutput(paneId: string, bytes: number): Promise<void> {
    return invoke<void>("pane_ack_output", { paneId, bytes });
  },

  closePane(paneId: string): Promise<boolean> {
    return invoke<boolean>("pane_close", { paneId });
  },

  readPaneScreen(paneId: string, lastLines?: number): Promise<string[]> {
    return invoke<string[]>("pane_read_screen", { paneId, lastLines });
  },
};
