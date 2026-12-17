import { invoke } from "@tauri-apps/api/core";
import { isTauriRuntime } from "../terminal/PtyClient";
import {
  DEFAULT_APP_CONFIG,
  type AppConfig,
  type ConfigPatch,
  type CustomTheme,
  type DataFolderKind,
  type EulaInfo,
  type LaunchState,
  type ManifestReloadResult,
  type SettingsTab,
  type SnippetKind,
  type UpdateCheckResult,
  type UpdateInfo,
  type UpdateNotice,
} from "./settingsTypes";

/** Browser / vitest fallbacks so the UI works without the Rust backend. */
const BROWSER_HOME = "C:\\Users\\User";

export function browserLaunchState(): LaunchState {
  return {
    eula_accepted: true,
    eula_version: 1,
    phase: "ready",
    default_folder: BROWSER_HOME,
    default_folder_missing: false,
    home: BROWSER_HOME,
  };
}

export function browserConfig(): AppConfig {
  return {
    ...DEFAULT_APP_CONFIG,
    eula_accepted_version: 1,
    mouse: { ...DEFAULT_APP_CONFIG.mouse },
    offered_integrations: [],
    agent_launch_overrides: {},
  };
}

function browserEulaInfo(): EulaInfo {
  return { version: 1, text: "", acknowledgements: [], app_version: "0.1.0" };
}

function call<T>(cmd: string, args: Record<string, unknown> | undefined, fallback: () => T): Promise<T> {
  if (!isTauriRuntime()) {
    return Promise.resolve(fallback());
  }
  return invoke<T>(cmd, args);
}

export const settingsClient = {
  // Launch gate
  launchState: (): Promise<LaunchState> =>
    call("app_launch_state", undefined, browserLaunchState),
  acceptEula: (): Promise<LaunchState> => call("eula_accept", undefined, browserLaunchState),
  quit: (): Promise<void> => call("app_quit", undefined, () => undefined),
  eulaInfo: (): Promise<EulaInfo> => call("eula_info", undefined, browserEulaInfo),

  // Default folder
  pickDefaultFolder: (start?: string | null): Promise<string | null> =>
    call("default_folder_pick", { start: start ?? null }, () => null),
  setDefaultFolder: (path: string | null): Promise<LaunchState> =>
    call("default_folder_set", { path }, browserLaunchState),

  // Config
  getConfig: (): Promise<AppConfig> => call("config_get", undefined, browserConfig),
  updateConfig: (patch: ConfigPatch): Promise<AppConfig> =>
    call("config_update", { patch }, () => {
      const base = browserConfig();
      return {
        ...base,
        ...patch,
        mouse: { ...base.mouse, ...(patch.mouse ?? {}) },
      } as AppConfig;
    }),

  // Themes and data folders
  listThemes: (): Promise<CustomTheme[]> => call("themes_list", undefined, () => []),
  openDataFolder: (kind: DataFolderKind): Promise<void> =>
    call("open_data_folder", { kind }, () => undefined),

  // Agents
  reloadManifests: (): Promise<ManifestReloadResult> =>
    call("agents_reload_manifests", undefined, () => ({ manifests: [], errors: [] })),
  setLaunchOverride: (manifestId: string, commandLine: string | null): Promise<AppConfig> =>
    call("agent_launch_override_set", { manifestId, commandLine }, browserConfig),

  // Snippets and history
  shellIntegrationSnippet: (kind: SnippetKind): Promise<string> =>
    call("shell_integration_snippet", { kind }, () => ""),
  clearEndedHistory: (): Promise<number> =>
    call("registry_clear_ended_history", undefined, () => 0),

  // Notifications
  notificationTest: (): Promise<void> => call("notification_test", undefined, () => undefined),

  // Settings window
  openSettingsWindow: (opts?: { tab?: SettingsTab; theme?: "dark" | "light" }): Promise<void> =>
    call(
      "open_settings_window",
      { tab: opts?.tab ?? null, theme: opts?.theme ?? null },
      () => undefined,
    ),

  // Updates
  checkNow: (): Promise<UpdateCheckResult> =>
    call("update_check_now", undefined, () => ({
      status: "upToDate" as const,
      info: null,
      current: "0.1.0",
    })),
  currentNotice: (): Promise<UpdateNotice | null> =>
    call("update_current_notice", undefined, () => null),
  showBanner: (info: UpdateInfo): Promise<void> =>
    call("update_show_banner", { info }, () => undefined),
  skipVersion: (version: string): Promise<void> =>
    call("update_skip_version", { version }, () => undefined),
  openDownload: (url: string): Promise<void> =>
    call("update_open_download", { url }, () => undefined),
};
