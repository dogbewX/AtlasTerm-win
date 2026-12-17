import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { AboutModal } from "../shell/AboutModal";
import { UpdateDialog } from "../shell/UpdateDialog";
import { useSettingsStore } from "../store/settingsStore";
import type { SettingsTab } from "../store/settingsTypes";
import { isTauriRuntime } from "../terminal/PtyClient";
import { AgentsTab } from "./settings/AgentsTab";
import { GeneralTab } from "./settings/GeneralTab";
import { MouseTab } from "./settings/MouseTab";
import { NotificationsTab } from "./settings/NotificationsTab";
import { ShortcutsTab } from "./settings/ShortcutsTab";
import { SETTINGS_TABS, parseSettingsTab } from "./settings/settingsWindowModel";
import "../styles/settings.css";

export function SettingsWindow() {
  const [tab, setTab] = useState<SettingsTab>(() =>
    parseSettingsTab(new URLSearchParams(window.location.search).get("tab")),
  );
  const loaded = useSettingsStore((s) => s.loaded);
  const load = useSettingsStore((s) => s.load);

  useEffect(() => {
    document.title = "AtlasTerm — Settings";
    void load({ window: "settings" });
  }, [load]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const unlisten = listen<string>("settings-window-tab", (event) => {
      setTab(parseSettingsTab(event.payload));
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, []);

  return (
    <div className="atlas-settings-window">
      <nav className="atlas-settings-tabs" role="tablist" aria-label="Settings">
        {SETTINGS_TABS.map((t) => (
          <button
            key={t.id}
            type="button"
            role="tab"
            aria-selected={t.id === tab}
            className={`atlas-settings-tab-btn${t.id === tab ? " is-active" : ""}`}
            onClick={() => setTab(t.id)}
          >
            {t.label}
          </button>
        ))}
      </nav>
      <main className="atlas-settings-body" role="tabpanel">
        {!loaded ? (
          <div className="atlas-settings-note">Loading…</div>
        ) : tab === "general" ? (
          <GeneralTab />
        ) : tab === "mouse" ? (
          <MouseTab />
        ) : tab === "agents" ? (
          <AgentsTab />
        ) : tab === "notifications" ? (
          <NotificationsTab />
        ) : (
          <ShortcutsTab />
        )}
      </main>
      <AboutModal />
      <UpdateDialog />
    </div>
  );
}
