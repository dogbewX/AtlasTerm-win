import { useEffect, useState } from "react";
import { sessionClient } from "../../store/SessionClient";
import { settingsClient } from "../../store/SettingsClient";
import { useSessionStore } from "../../store/sessionStore";
import type { AgentManifest } from "../../store/sessionTypes";
import { useSettingsStore } from "../../store/settingsStore";
import { Select, SettingRow, SettingsGroup, Toggle } from "./controls";
import {
  MAX_NOTIFY_DELAY_MS,
  NOTIFICATION_STYLE_OPTIONS,
  clampNotifyDelay,
  isAgentMuted,
  toggleMutedAgent,
} from "./settingsWindowModel";

export function NotificationsTab() {
  const config = useSettingsStore((s) => s.config);
  const updateConfig = useSettingsStore((s) => s.updateConfig);
  const manifestsVersion = useSettingsStore((s) => s.manifestsVersion);
  const storeManifests = useSessionStore((s) => s.manifests);

  const [manifests, setManifests] = useState<AgentManifest[]>(storeManifests);
  const [delayDraft, setDelayDraft] = useState(String(config.notify_delay_ms));
  const [testResult, setTestResult] = useState<string | null>(null);

  // The Settings window does not initialize the session store, so load manifests directly.
  useEffect(() => {
    sessionClient
      .getManifests()
      .then((list) => {
        if (list.length > 0) setManifests(list);
      })
      .catch(() => {});
  }, [manifestsVersion]);

  useEffect(() => {
    setDelayDraft(String(config.notify_delay_ms));
  }, [config.notify_delay_ms]);

  const commitDelay = () => {
    const value = clampNotifyDelay(delayDraft);
    if (value === null) {
      setDelayDraft(String(config.notify_delay_ms));
      return;
    }
    setDelayDraft(String(value));
    if (value !== config.notify_delay_ms) {
      void updateConfig({ notify_delay_ms: value });
    }
  };

  const muted = config.sound_muted_agents ?? [];

  return (
    <div className="atlas-settings-tab">
      <SettingsGroup title="Agent attention">
        <SettingRow label="Notify when an agent is blocked">
          <Toggle
            label="Notify when an agent is blocked"
            checked={config.notify_blocked}
            onChange={(v) => void updateConfig({ notify_blocked: v })}
          />
        </SettingRow>
        <SettingRow label="Notify when an agent finishes">
          <Toggle
            label="Notify when an agent finishes"
            checked={config.notify_done}
            onChange={(v) => void updateConfig({ notify_done: v })}
          />
        </SettingRow>
        <SettingRow
          label="Style"
          caption="Auto shows an in-app toast while the window is active, a Windows notification otherwise."
        >
          <Select
            label="Style"
            value={config.notification_style}
            options={NOTIFICATION_STYLE_OPTIONS}
            onChange={(v) => void updateConfig({ notification_style: v })}
          />
        </SettingRow>
        <SettingRow label="Delay before notifying" caption={`Milliseconds, 0–${MAX_NOTIFY_DELAY_MS}.`}>
          <input
            type="number"
            className="atlas-input atlas-settings-number"
            aria-label="Delay before notifying"
            min={0}
            max={MAX_NOTIFY_DELAY_MS}
            step={100}
            value={delayDraft}
            onChange={(e) => setDelayDraft(e.target.value)}
            onBlur={commitDelay}
            onKeyDown={(e) => {
              if (e.key === "Enter") commitDelay();
            }}
          />
        </SettingRow>
      </SettingsGroup>

      <SettingsGroup title="Sounds">
        <SettingRow label="Play sounds">
          <Toggle
            label="Play sounds"
            checked={config.sound_enabled}
            onChange={(v) => void updateConfig({ sound_enabled: v })}
          />
        </SettingRow>
        <SettingRow label="Mute sounds for">
          <div className="atlas-settings-checklist">
            {manifests.length === 0 ? (
              <span className="atlas-settings-note">No agent manifests loaded.</span>
            ) : (
              manifests.map((m) => (
                <label key={m.id} className="atlas-settings-check">
                  <input
                    type="checkbox"
                    checked={isAgentMuted(muted, m.id)}
                    disabled={!config.sound_enabled}
                    onChange={(e) =>
                      void updateConfig({
                        sound_muted_agents: toggleMutedAgent(muted, m.id, e.target.checked),
                      })
                    }
                  />
                  <span>{m.displayName || m.id}</span>
                </label>
              ))
            )}
          </div>
        </SettingRow>
      </SettingsGroup>

      <div className="atlas-settings-actions">
        <button
          type="button"
          className="atlas-btn"
          onClick={() => {
            setTestResult(null);
            settingsClient.notificationTest().catch((e: unknown) => setTestResult(String(e)));
          }}
        >
          Send test notification
        </button>
        {testResult ? <span className="atlas-settings-error">{testResult}</span> : null}
      </div>
    </div>
  );
}
