import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import {
  computeLaunchPhase,
  manualCheckResultText,
  mapMouse,
  resolveAppearance,
  type EffectiveAppearance,
} from "../settings/settingsModel";
import { isTauriRuntime } from "../terminal/PtyClient";
import { terminalManager } from "../terminal/TerminalManager";
import { resolveTerminalThemeChoice } from "../terminal/TerminalThemes";
import { useSessionStore } from "./sessionStore";
import { browserConfig, settingsClient } from "./SettingsClient";
import type {
  AppConfig,
  ConfigPatch,
  CustomTheme,
  EulaInfo,
  LaunchState,
  ManifestReloadResult,
  SettingsTab,
  UpdateInfo,
  UpdateNotice,
} from "./settingsTypes";

export type SettingsWindowKind = "main" | "settings";

export interface ClipboardWriteRequest {
  paneId: string;
  text: string;
}

export interface SettingsStore {
  windowKind: SettingsWindowKind;
  loaded: boolean;
  config: AppConfig;
  launch: LaunchState | null;
  customThemes: CustomTheme[];
  eulaInfo: EulaInfo | null;
  aboutOpen: boolean;
  updateNotice: UpdateNotice | null;
  /** In memory only: `×` hides the banner until the next launch. */
  bannerDismissed: boolean;
  updateDialog: UpdateInfo | null;
  clipboardRequest: ClipboardWriteRequest | null;
  updateChecking: boolean;
  updateCheckMessage: string | null;
  /** Bumped on `manifests-changed` so views can refetch. */
  manifestsVersion: number;

  load(opts?: { window?: SettingsWindowKind }): Promise<void>;
  refreshLaunch(): Promise<void>;
  acceptEula(): Promise<void>;
  quit(): Promise<void>;
  pickDefaultFolder(): Promise<boolean>;
  setDefaultFolder(path: string | null): Promise<void>;
  updateConfig(patch: ConfigPatch): Promise<AppConfig | null>;
  applyConfig(cfg: AppConfig): void;
  refreshThemes(): Promise<void>;
  loadEulaInfo(): Promise<EulaInfo | null>;
  openAbout(): void;
  closeAbout(): void;
  openSettings(tab?: SettingsTab): Promise<void>;
  checkForUpdates(): Promise<void>;
  showUpdateDialog(info: UpdateInfo): void;
  closeUpdateDialog(): void;
  remindLater(): Promise<void>;
  skipVersion(): Promise<void>;
  downloadUpdate(): Promise<void>;
  dismissBanner(): void;
  requestClipboardWrite(paneId: string, text: string): void;
  resolveClipboardRequest(allow: boolean): void;
  setManifestReload(result: ManifestReloadResult): void;
}

let loadPromise: Promise<void> | null = null;
let mediaListenerInstalled = false;
let appliedEffective: EffectiveAppearance | null = null;

function prefersDark(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return true;
  }
  return window.matchMedia("(prefers-color-scheme: dark)").matches;
}

export const useSettingsStore = create<SettingsStore>((set, get) => ({
  windowKind: "main",
  loaded: false,
  config: browserConfig(),
  launch: null,
  customThemes: [],
  eulaInfo: null,
  aboutOpen: false,
  updateNotice: null,
  bannerDismissed: false,
  updateDialog: null,
  clipboardRequest: null,
  updateChecking: false,
  updateCheckMessage: null,
  manifestsVersion: 0,

  load(opts) {
    if (loadPromise) {
      return loadPromise;
    }
    set({ windowKind: opts?.window ?? "main" });
    loadPromise = (async () => {
      const [launch, config, customThemes, notice] = await Promise.all([
        settingsClient.launchState(),
        settingsClient.getConfig(),
        settingsClient.listThemes().catch(() => [] as CustomTheme[]),
        settingsClient.currentNotice().catch(() => null),
      ]);
      set({ customThemes });
      // Apply preferences before the launch state lets the shell (and its terminals) render.
      get().applyConfig(config);
      set({ launch, loaded: true });
      if (notice) {
        handleNotice(notice);
      }

      if (isTauriRuntime()) {
        void listen<AppConfig>("config-changed", (event) => {
          get().applyConfig(event.payload);
        });
        void listen<UpdateNotice>("update-available", (event) => {
          handleNotice(event.payload);
        });
        void listen<ManifestReloadResult>("manifests-changed", (event) => {
          get().setManifestReload(event.payload);
        });
      }
      if (
        !mediaListenerInstalled &&
        typeof window !== "undefined" &&
        typeof window.matchMedia === "function"
      ) {
        mediaListenerInstalled = true;
        window
          .matchMedia("(prefers-color-scheme: dark)")
          .addEventListener("change", () => {
            if (get().config.appearance === "system") {
              get().applyConfig(get().config);
            }
          });
      }
    })().catch((error: unknown) => {
      console.warn("settings: load failed", error);
      // Never leave the window stuck on the loading view.
      set({ launch: get().launch ?? fallbackLaunch(), loaded: true });
    });
    return loadPromise;
  },

  async refreshLaunch() {
    const launch = await settingsClient.launchState();
    set({ launch });
  },

  async acceptEula() {
    const launch = await settingsClient.acceptEula();
    set({ launch });
  },

  async quit() {
    await settingsClient.quit();
  },

  async pickDefaultFolder() {
    const start = get().launch?.default_folder ?? get().config.default_folder ?? null;
    const picked = await settingsClient.pickDefaultFolder(start);
    if (!picked) {
      return false;
    }
    await get().setDefaultFolder(picked);
    return true;
  },

  async setDefaultFolder(path) {
    const launch = await settingsClient.setDefaultFolder(path);
    set({ launch });
  },

  async updateConfig(patch) {
    try {
      const cfg = await settingsClient.updateConfig(patch);
      get().applyConfig(cfg);
      return cfg;
    } catch (error) {
      console.warn("settings: config_update failed", error);
      return null;
    }
  },

  applyConfig(cfg) {
    const effective = resolveAppearance(cfg.appearance, prefersDark());
    set({ config: cfg });
    const sessions = useSessionStore.getState();
    if (appliedEffective !== effective || sessions.theme !== effective) {
      appliedEffective = effective;
      sessions.setTheme(effective);
    }
    terminalManager.setTerminalTheme(
      resolveTerminalThemeChoice(cfg.terminal_theme, effective, get().customThemes),
    );
    terminalManager.setFontOptions({ fontFamily: cfg.font_family, fontSize: cfg.font_size });
    terminalManager.setMousePreferences(mapMouse(cfg.mouse));
  },

  async refreshThemes() {
    const customThemes = await settingsClient.listThemes().catch(() => [] as CustomTheme[]);
    set({ customThemes });
    get().applyConfig(get().config);
  },

  async loadEulaInfo() {
    const cached = get().eulaInfo;
    if (cached) {
      return cached;
    }
    try {
      const info = await settingsClient.eulaInfo();
      set({ eulaInfo: info });
      return info;
    } catch (error) {
      console.warn("settings: eula_info failed", error);
      return null;
    }
  },

  openAbout() {
    set({ aboutOpen: true });
    void get().loadEulaInfo();
  },

  closeAbout() {
    set({ aboutOpen: false });
  },

  async openSettings(tab) {
    await settingsClient.openSettingsWindow({ tab, theme: useSessionStore.getState().theme });
  },

  async checkForUpdates() {
    if (get().updateChecking) {
      return;
    }
    set({ updateChecking: true, updateCheckMessage: null });
    try {
      const result = await settingsClient.checkNow();
      set({ updateCheckMessage: manualCheckResultText(result) });
      if (result.status === "available" && result.info) {
        set({ updateDialog: result.info });
      }
    } catch {
      set({
        updateCheckMessage: manualCheckResultText({ status: "failed", info: null, current: "" }),
      });
    } finally {
      set({ updateChecking: false });
    }
  },

  showUpdateDialog(info) {
    set({ updateDialog: info });
  },

  closeUpdateDialog() {
    set({ updateDialog: null });
  },

  async remindLater() {
    const info = get().updateDialog;
    set({ updateDialog: null });
    if (info) {
      // Show it locally right away; the `update-available` event updates other windows.
      set({ updateNotice: { info, presentation: "banner" }, bannerDismissed: false });
      await settingsClient.showBanner(info).catch(() => {});
    }
  },

  async skipVersion() {
    const info = get().updateDialog ?? get().updateNotice?.info ?? null;
    set({ updateDialog: null });
    if (!info) {
      return;
    }
    if (get().updateNotice?.info.version === info.version) {
      set({ updateNotice: null });
    }
    await settingsClient.skipVersion(info.version).catch((error: unknown) => {
      console.warn("settings: update_skip_version failed", error);
    });
  },

  async downloadUpdate() {
    const info = get().updateDialog ?? get().updateNotice?.info ?? null;
    set({ updateDialog: null });
    if (!info) {
      return;
    }
    await settingsClient.openDownload(info.download_url).catch((error: unknown) => {
      console.warn("settings: update_open_download failed", error);
    });
  },

  dismissBanner() {
    set({ bannerDismissed: true });
  },

  requestClipboardWrite(paneId, text) {
    set({ clipboardRequest: { paneId, text } });
  },

  resolveClipboardRequest(allow) {
    const request = get().clipboardRequest;
    set({ clipboardRequest: null });
    if (!request) {
      return;
    }
    if (allow) {
      void navigator.clipboard?.writeText(request.text).catch(() => {});
    }
    terminalManager.focus(request.paneId);
  },

  setManifestReload(_result) {
    set((state) => ({ manifestsVersion: state.manifestsVersion + 1 }));
  },
}));

function fallbackLaunch(): LaunchState {
  // Backend unreachable: keep the gate closed rather than spawning shells unchecked.
  return {
    eula_accepted: !isTauriRuntime(),
    eula_version: 1,
    phase: isTauriRuntime() ? "eula" : "ready",
    default_folder: "",
    default_folder_missing: false,
    home: "",
  };
}

/** Routes an `update-available` notice: dialogs only open in the main window. */
function handleNotice(notice: UpdateNotice): void {
  const store = useSettingsStore.getState();
  if (notice.presentation === "dialog") {
    if (store.windowKind === "main") {
      useSettingsStore.setState({ updateDialog: notice.info, updateNotice: notice });
    }
    return;
  }
  useSettingsStore.setState({ updateNotice: notice });
}

/** The main window's launch phase, or `null` while loading. */
export function useLaunchPhase() {
  return useSettingsStore((s) => computeLaunchPhase(s.launch));
}
