import { useEffect, useState } from "react";
import {
  HISTORY_OPTIONS,
  MAX_FONT_SIZE,
  MIN_FONT_SIZE,
  OUTPUT_LIMIT_OPTIONS,
  clampFontSize,
} from "../../settings/settingsModel";
import { settingsClient } from "../../store/SettingsClient";
import { useSettingsStore } from "../../store/settingsStore";
import type { AppearanceMode, SnippetKind } from "../../store/settingsTypes";
import { isTauriRuntime, tauriPtyTransport, type ShellProfile } from "../../terminal/PtyClient";
import { Segmented, Select, SettingRow, SettingsGroup, Toggle } from "./controls";
import {
  CLEAR_HISTORY_CONFIRM_TEXT,
  SNIPPET_KINDS,
  middleTruncate,
  samePath,
} from "./settingsWindowModel";

const APPEARANCE_OPTIONS: { value: AppearanceMode; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

export function GeneralTab() {
  const config = useSettingsStore((s) => s.config);
  const launch = useSettingsStore((s) => s.launch);
  const customThemes = useSettingsStore((s) => s.customThemes);
  const updateConfig = useSettingsStore((s) => s.updateConfig);
  const pickDefaultFolder = useSettingsStore((s) => s.pickDefaultFolder);
  const setDefaultFolder = useSettingsStore((s) => s.setDefaultFolder);
  const refreshThemes = useSettingsStore((s) => s.refreshThemes);
  const checkForUpdates = useSettingsStore((s) => s.checkForUpdates);
  const updateChecking = useSettingsStore((s) => s.updateChecking);
  const updateCheckMessage = useSettingsStore((s) => s.updateCheckMessage);
  const openAbout = useSettingsStore((s) => s.openAbout);

  const [shells, setShells] = useState<ShellProfile[]>([]);
  const [folderError, setFolderError] = useState<string | null>(null);
  const [snippetOpen, setSnippetOpen] = useState(false);
  const [clearConfirmOpen, setClearConfirmOpen] = useState(false);
  const [clearResult, setClearResult] = useState<string | null>(null);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    tauriPtyTransport
      .listShells()
      .then(setShells)
      .catch(() => setShells([]));
    void refreshThemes();
  }, [refreshThemes]);

  const folder = launch?.default_folder ?? config.default_folder ?? "";
  const isHome = samePath(folder, launch?.home);

  const shellOptions: { value: string; label: string }[] = [
    { value: "", label: "Auto" },
    ...shells.map((s) => ({ value: s.id, label: s.name })),
  ];
  if (config.default_shell_id && !shells.some((s) => s.id === config.default_shell_id)) {
    shellOptions.push({ value: config.default_shell_id, label: config.default_shell_id });
  }

  const themeOptions: { value: string; label: string }[] = [
    { value: "match", label: "Match appearance" },
    { value: "atlas-dark", label: "Atlas Dark" },
    { value: "atlas-light", label: "Atlas Light" },
    ...customThemes.map((t) => ({ value: t.id, label: t.theme.name || t.id })),
  ];
  if (!themeOptions.some((o) => o.value === config.terminal_theme)) {
    themeOptions.push({ value: config.terminal_theme, label: config.terminal_theme });
  }

  const runFolderAction = async (action: () => Promise<unknown>) => {
    setFolderError(null);
    try {
      await action();
    } catch (error) {
      setFolderError(String(error));
    }
  };

  return (
    <div className="atlas-settings-tab">
      <SettingsGroup title="Sessions">
        <SettingRow
          label="Group sessions by folder automatically"
          caption="Sessions stay in the section they were created in; turn on to move them to a section whose default folder contains their current directory."
        >
          <Toggle
            label="Group sessions by folder automatically"
            checked={config.group_sessions_by_folder}
            onChange={(v) => void updateConfig({ group_sessions_by_folder: v })}
          />
        </SettingRow>
        <SettingRow
          label="Name new sessions as they are created"
          caption="New sessions open with their name selected."
        >
          <Toggle
            label="Name new sessions as they are created"
            checked={config.name_new_sessions}
            onChange={(v) => void updateConfig({ name_new_sessions: v })}
          />
        </SettingRow>
        <SettingRow
          label="Keep running in the system tray when the window is closed"
          caption="Closing the window hides it; sessions keep running. Quit from the tray menu."
        >
          <Toggle
            label="Keep running in the system tray when the window is closed"
            checked={config.keep_running_in_tray}
            onChange={(v) => void updateConfig({ keep_running_in_tray: v })}
          />
        </SettingRow>
        <SettingRow label="Default folder">
          <span className="atlas-settings-path" title={folder}>
            {middleTruncate(folder)}
          </span>
          <button
            type="button"
            className="atlas-btn"
            onClick={() => void runFolderAction(() => pickDefaultFolder())}
          >
            Choose…
          </button>
          <button
            type="button"
            className="atlas-btn"
            disabled={isHome}
            onClick={() => void runFolderAction(() => setDefaultFolder(null))}
          >
            Reset to Home
          </button>
        </SettingRow>
        {folderError ? <div className="atlas-settings-error">{folderError}</div> : null}
        <SettingRow label="Default shell">
          <Select
            label="Default shell"
            value={config.default_shell_id ?? ""}
            options={shellOptions}
            onChange={(v) => void updateConfig({ default_shell_id: v === "" ? null : v })}
          />
        </SettingRow>
      </SettingsGroup>

      <SettingsGroup title="Appearance">
        <SettingRow label="Appearance">
          <Select
            label="Appearance"
            value={config.appearance}
            options={APPEARANCE_OPTIONS}
            onChange={(v) => void updateConfig({ appearance: v })}
          />
        </SettingRow>
        <SettingRow label="Terminal theme">
          <Select
            label="Terminal theme"
            value={config.terminal_theme}
            options={themeOptions}
            onChange={(v) => void updateConfig({ terminal_theme: v })}
          />
          <button
            type="button"
            className="atlas-btn"
            onClick={() => void settingsClient.openDataFolder("themes").catch(() => {})}
          >
            Open themes folder
          </button>
        </SettingRow>
        <SettingRow label="Font size">
          <div className="atlas-settings-stepper">
            <button
              type="button"
              className="atlas-btn"
              aria-label="Decrease font size"
              disabled={config.font_size <= MIN_FONT_SIZE}
              onClick={() => void updateConfig({ font_size: clampFontSize(config.font_size - 1) })}
            >
              −
            </button>
            <span className="atlas-settings-stepper-value">{config.font_size}</span>
            <button
              type="button"
              className="atlas-btn"
              aria-label="Increase font size"
              disabled={config.font_size >= MAX_FONT_SIZE}
              onClick={() => void updateConfig({ font_size: clampFontSize(config.font_size + 1) })}
            >
              +
            </button>
          </div>
        </SettingRow>
      </SettingsGroup>

      <SettingsGroup title="Shell integration">
        <SettingRow label="Shell integration" caption="Applies to new sessions.">
          <Toggle
            label="Shell integration"
            checked={config.shell_integration}
            onChange={(v) => void updateConfig({ shell_integration: v })}
          />
        </SettingRow>
        <SettingRow label="Log command output">
          <Toggle
            label="Log command output"
            checked={config.log_command_output}
            onChange={(v) => void updateConfig({ log_command_output: v })}
          />
        </SettingRow>
        <SettingRow label="Output kept per command">
          <Select
            label="Output kept per command"
            value={config.command_output_limit_kb}
            options={OUTPUT_LIMIT_OPTIONS}
            onChange={(v) => void updateConfig({ command_output_limit_kb: v })}
          />
        </SettingRow>
        <SettingRow label="Shell integration snippet">
          <button type="button" className="atlas-btn" onClick={() => setSnippetOpen(true)}>
            Show snippet
          </button>
        </SettingRow>
      </SettingsGroup>

      <SettingsGroup title="History">
        <SettingRow label="Keep session history for">
          <Select
            label="Keep session history for"
            value={config.session_history_days}
            options={HISTORY_OPTIONS}
            onChange={(v) => void updateConfig({ session_history_days: v })}
          />
          <button
            type="button"
            className="atlas-btn"
            onClick={() => {
              setClearResult(null);
              setClearConfirmOpen(true);
            }}
          >
            Clear ended history…
          </button>
        </SettingRow>
        {clearResult ? <div className="atlas-settings-note">{clearResult}</div> : null}
      </SettingsGroup>

      <SettingsGroup title="Updates">
        <SettingRow
          label="Automatically check for new versions"
          caption="Checks once a day. Check for Updates… always works."
        >
          <Toggle
            label="Automatically check for new versions"
            checked={config.update_automatically_check}
            onChange={(v) => void updateConfig({ update_automatically_check: v })}
          />
        </SettingRow>
        <div className="atlas-settings-actions">
          <button
            type="button"
            className="atlas-btn"
            disabled={updateChecking}
            onClick={() => void checkForUpdates()}
          >
            Check for Updates…
          </button>
          <button type="button" className="atlas-btn" onClick={openAbout}>
            About AtlasTerm
          </button>
          {updateChecking ? (
            <span className="atlas-settings-note">Checking…</span>
          ) : updateCheckMessage ? (
            <span className="atlas-settings-note">{updateCheckMessage}</span>
          ) : null}
        </div>
      </SettingsGroup>

      {snippetOpen ? <SnippetModal onClose={() => setSnippetOpen(false)} /> : null}
      {clearConfirmOpen ? (
        <ClearHistoryConfirm
          onCancel={() => setClearConfirmOpen(false)}
          onConfirm={async () => {
            setClearConfirmOpen(false);
            try {
              const removed = await settingsClient.clearEndedHistory();
              setClearResult(
                removed === 1 ? "Removed 1 ended session." : `Removed ${removed} ended sessions.`,
              );
            } catch (error) {
              setClearResult(String(error));
            }
          }}
        />
      ) : null}
    </div>
  );
}

function SnippetModal({ onClose }: { onClose: () => void }) {
  const [kind, setKind] = useState<SnippetKind>("powershell");
  const [text, setText] = useState("");

  useEffect(() => {
    let cancelled = false;
    settingsClient
      .shellIntegrationSnippet(kind)
      .then((snippet) => {
        if (!cancelled) setText(snippet);
      })
      .catch((error: unknown) => {
        if (!cancelled) setText(String(error));
      });
    return () => {
      cancelled = true;
    };
  }, [kind]);

  return (
    <div
      className="atlas-modal-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        className="atlas-modal atlas-settings-snippet-modal"
        role="dialog"
        aria-modal="true"
        aria-label="Shell integration snippet"
        tabIndex={-1}
        ref={(el) => el?.focus()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            onClose();
          }
        }}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">Shell integration snippet</span>
        </div>
        <Segmented label="Shell" value={kind} options={SNIPPET_KINDS} onChange={setKind} />
        <pre className="atlas-settings-snippet" tabIndex={0}>
          {text}
        </pre>
        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn atlas-btn-primary" onClick={onClose}>
            Done
          </button>
        </div>
      </div>
    </div>
  );
}

function ClearHistoryConfirm({
  onCancel,
  onConfirm,
}: {
  onCancel: () => void;
  onConfirm: () => void;
}) {
  return (
    <div className="atlas-modal-backdrop">
      <div
        className="atlas-modal atlas-modal-compact"
        role="alertdialog"
        aria-modal="true"
        aria-label="Clear ended history"
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            onCancel();
          }
        }}
      >
        <p className="atlas-gate-body">{CLEAR_HISTORY_CONFIRM_TEXT}</p>
        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn" ref={(el) => el?.focus()} onClick={onCancel}>
            Cancel
          </button>
          <button type="button" className="atlas-btn atlas-btn-primary" onClick={onConfirm}>
            Clear
          </button>
        </div>
      </div>
    </div>
  );
}
