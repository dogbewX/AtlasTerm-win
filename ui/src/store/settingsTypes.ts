/**
 * TS mirrors of the Rust settings types (crates/atlasterm-core/src/config, eula, update,
 * theme and crates/atlasterm-app/src/settings_commands.rs / update_service.rs).
 *
 * `config.json` uses snake_case keys on disk and over IPC, so these mirrors do too.
 */

import type { AgentManifest } from "./sessionTypes";

export type AppearanceMode = "system" | "light" | "dark";
export type ClipboardTarget = "off" | "selectionBuffer" | "clipboard";
export type RightClickAction = "contextMenu" | "paste";
export type AppClipboardWrite = "ask" | "always" | "never";
export type NotificationStyle = "auto" | "toast_only" | "system_only" | "both" | "off";

export interface MousePreferencesConfig {
  report_mouse_to_apps: boolean;
  copy_on_select: ClipboardTarget;
  middle_click_paste: ClipboardTarget;
  right_click: RightClickAction;
  allow_app_clipboard_write: AppClipboardWrite;
  warn_on_multiline_paste: boolean;
}

export interface AppConfig {
  eula_accepted_version: number;
  default_folder: string | null;
  default_shell_id: string | null;
  appearance: AppearanceMode;
  terminal_theme: string;
  font_family: string;
  font_size: number;
  group_sessions_by_folder: boolean;
  name_new_sessions: boolean;
  shell_integration: boolean;
  log_command_output: boolean;
  command_output_limit_kb: number;
  session_history_days: number;
  mouse: MousePreferencesConfig;
  update_automatically_check: boolean;
  update_skipped_version: string | null;
  update_last_check_unix: number | null;
  offered_integrations: string[];
  agent_launch_overrides: Record<string, string[]>;
  notify_blocked: boolean;
  notify_done: boolean;
  notification_style: NotificationStyle;
  notify_delay_ms: number;
  sound_enabled: boolean;
  sound_muted_agents: string[];
  keep_running_in_tray: boolean;
  [extra: string]: unknown;
}

/** Keys the UI may send through `config_update` (Rust-owned keys are rejected there). */
export type ConfigPatch = Partial<
  Omit<
    AppConfig,
    | "eula_accepted_version"
    | "offered_integrations"
    | "update_last_check_unix"
    | "agent_launch_overrides"
    | "mouse"
  >
> & { mouse?: Partial<MousePreferencesConfig> };

export type LaunchPhase = "eula" | "defaultFolder" | "ready";

export interface LaunchState {
  eula_accepted: boolean;
  eula_version: number;
  phase: LaunchPhase;
  default_folder: string;
  default_folder_missing: boolean;
  home: string;
}

export interface Acknowledgement {
  name: string;
  licence: string;
  url: string;
}

export interface EulaInfo {
  version: number;
  text: string;
  acknowledgements: Acknowledgement[];
  app_version: string;
}

export interface Rgb {
  r: number;
  g: number;
  b: number;
}

export type ThemeVariant = "light" | "dark";

/** Core `TerminalTheme` serde shape (crates/atlasterm-core/src/theme/mod.rs). */
export interface TerminalTheme {
  name: string;
  variant: ThemeVariant;
  background: Rgb;
  foreground: Rgb;
  cursor: Rgb;
  selection: Rgb;
  ansi: Rgb[];
}

export interface CustomTheme {
  id: string;
  theme: TerminalTheme;
}

export interface UpdateInfo {
  current: string;
  version: string;
  released: string | null;
  download_url: string;
}

export interface UpdateNotice {
  info: UpdateInfo;
  presentation: "dialog" | "banner";
}

export interface UpdateCheckResult {
  status: "available" | "upToDate" | "failed";
  info: UpdateInfo | null;
  current: string;
}

export interface ManifestLoadError {
  file: string;
  message: string;
}

export interface ManifestReloadResult {
  manifests: AgentManifest[];
  errors: ManifestLoadError[];
}

export type SettingsTab = "general" | "mouse" | "agents" | "notifications" | "shortcuts";
export type SnippetKind = "powershell" | "bash" | "zsh" | "fish";
export type DataFolderKind = "themes" | "agents";

export const DEFAULT_MOUSE_CONFIG: MousePreferencesConfig = {
  report_mouse_to_apps: true,
  copy_on_select: "selectionBuffer",
  middle_click_paste: "selectionBuffer",
  right_click: "contextMenu",
  allow_app_clipboard_write: "ask",
  warn_on_multiline_paste: true,
};

export const DEFAULT_APP_CONFIG: AppConfig = {
  eula_accepted_version: 0,
  default_folder: null,
  default_shell_id: null,
  appearance: "system",
  terminal_theme: "match",
  font_family: "Cascadia Mono, Consolas, monospace",
  font_size: 13,
  group_sessions_by_folder: false,
  name_new_sessions: true,
  shell_integration: true,
  log_command_output: true,
  command_output_limit_kb: 32,
  session_history_days: 90,
  mouse: { ...DEFAULT_MOUSE_CONFIG },
  update_automatically_check: true,
  update_skipped_version: null,
  update_last_check_unix: null,
  offered_integrations: [],
  agent_launch_overrides: {},
  notify_blocked: true,
  notify_done: true,
  notification_style: "auto",
  notify_delay_ms: 1500,
  sound_enabled: true,
  sound_muted_agents: [],
  keep_running_in_tray: false,
};
