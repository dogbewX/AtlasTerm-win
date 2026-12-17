import { useCallback, useEffect, useState } from "react";
import { integrationClient, sessionClient } from "../../store/SessionClient";
import { settingsClient } from "../../store/SettingsClient";
import type { AtlasPathStatus, IntegrationStatus } from "../../store/integrationTypes";
import type { AgentManifest } from "../../store/sessionTypes";
import { useSettingsStore } from "../../store/settingsStore";
import type { ManifestLoadError } from "../../store/settingsTypes";
import { SettingsGroup } from "./controls";
import { integrationCliText, integrationStatusText, overrideToText } from "./settingsWindowModel";

export function AgentsTab() {
  return (
    <div className="atlas-settings-tab">
      <AtlasCommandGroup />
      <IntegrationsGroup />
      <LaunchOverridesGroup />
    </div>
  );
}

function AtlasCommandGroup() {
  const [status, setStatus] = useState<AtlasPathStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    integrationClient
      .pathStatus()
      .then(setStatus)
      .catch((e: unknown) => setError(String(e)));
  }, []);

  const install = async () => {
    setBusy(true);
    setError(null);
    try {
      setStatus(await integrationClient.pathInstall());
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SettingsGroup title="atlas command">
      <div className="atlas-settings-row">
        <div className="atlas-settings-row-text">
          <div className="atlas-settings-path" title={status?.binaryPath ?? ""}>
            {status?.binaryPath ?? "—"}
          </div>
          <div className="atlas-settings-caption">
            {status?.onPath ? "On PATH" : "Not on PATH"}
          </div>
        </div>
        <div className="atlas-settings-control">
          <button type="button" className="atlas-btn" disabled={busy} onClick={() => void install()}>
            {status?.binaryInstalled ? "Reinstall `atlas` command" : "Install `atlas` command"}
          </button>
        </div>
      </div>
      {error ? <div className="atlas-settings-error">{error}</div> : null}
    </SettingsGroup>
  );
}

function IntegrationsGroup() {
  const [rows, setRows] = useState<IntegrationStatus[]>([]);
  const [rowErrors, setRowErrors] = useState<Record<string, string>>({});
  const [busyKind, setBusyKind] = useState<string | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    setLoadError(null);
    try {
      setRows(await integrationClient.status());
    } catch (e) {
      setLoadError(String(e));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const act = async (row: IntegrationStatus) => {
    setBusyKind(row.kind);
    setRowErrors((prev) => ({ ...prev, [row.kind]: "" }));
    try {
      const result = row.installed
        ? await integrationClient.uninstall(row.kind, false)
        : (await integrationClient.install([row.kind])).find((r) => r.kind === row.kind);
      if (result && !result.ok) {
        setRowErrors((prev) => ({ ...prev, [row.kind]: result.message }));
      }
    } catch (e) {
      setRowErrors((prev) => ({ ...prev, [row.kind]: String(e) }));
    } finally {
      setBusyKind(null);
      await refresh();
    }
  };

  return (
    <SettingsGroup title="Hook integrations">
      <table className="atlas-settings-table">
        <thead>
          <tr>
            <th>Kind</th>
            <th>Mechanism</th>
            <th>Status</th>
            <th>CLI</th>
            <th>Config file</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr key={row.kind}>
              <td>{row.kind}</td>
              <td>{row.mechanism}</td>
              <td>{integrationStatusText(row)}</td>
              <td>{integrationCliText(row)}</td>
              <td className="atlas-settings-selectable atlas-settings-mono">
                {row.configPath ?? "—"}
                {rowErrors[row.kind] ? (
                  <div className="atlas-settings-error">{rowErrors[row.kind]}</div>
                ) : null}
              </td>
              <td>
                {row.mechanism === "hook" ? (
                  <button
                    type="button"
                    className="atlas-btn"
                    disabled={busyKind !== null}
                    onClick={() => void act(row)}
                  >
                    {row.installed ? "Uninstall" : "Install"}
                  </button>
                ) : null}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {loadError ? <div className="atlas-settings-error">{loadError}</div> : null}
      <div className="atlas-settings-actions">
        <button type="button" className="atlas-btn" onClick={() => void refresh()}>
          Refresh
        </button>
      </div>
    </SettingsGroup>
  );
}

function LaunchOverridesGroup() {
  const overrides = useSettingsStore((s) => s.config.agent_launch_overrides);
  const manifestsVersion = useSettingsStore((s) => s.manifestsVersion);
  const applyConfig = useSettingsStore((s) => s.applyConfig);
  const setManifestReload = useSettingsStore((s) => s.setManifestReload);

  const [manifests, setManifests] = useState<AgentManifest[]>([]);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [rowErrors, setRowErrors] = useState<Record<string, string>>({});
  const [reloadSummary, setReloadSummary] = useState<string | null>(null);
  const [reloadErrors, setReloadErrors] = useState<ManifestLoadError[]>([]);

  useEffect(() => {
    sessionClient
      .getManifests()
      .then(setManifests)
      .catch(() => setManifests([]));
  }, [manifestsVersion]);

  const save = async (id: string, line: string | null) => {
    setRowErrors((prev) => ({ ...prev, [id]: "" }));
    try {
      const cfg = await settingsClient.setLaunchOverride(id, line);
      applyConfig(cfg);
      setDrafts((prev) => {
        const next = { ...prev };
        delete next[id];
        return next;
      });
    } catch (e) {
      setRowErrors((prev) => ({ ...prev, [id]: String(e) }));
    }
  };

  const reload = async () => {
    try {
      const result = await settingsClient.reloadManifests();
      setManifests(result.manifests);
      setReloadErrors(result.errors);
      setReloadSummary(
        result.manifests.length === 1 ? "Loaded 1 manifest." : `Loaded ${result.manifests.length} manifests.`,
      );
      setManifestReload(result);
    } catch (e) {
      setReloadSummary(String(e));
      setReloadErrors([]);
    }
  };

  return (
    <SettingsGroup title="Launch command overrides">
      <div className="atlas-settings-overrides">
        {manifests.map((m) => {
          const saved = overrideToText(overrides[m.id]);
          const value = drafts[m.id] ?? saved;
          return (
            <div key={m.id} className="atlas-settings-override-row">
              <span className="atlas-settings-override-name">{m.displayName}</span>
              <input
                className="atlas-input atlas-settings-mono atlas-settings-override-input"
                aria-label={`${m.displayName} launch command`}
                placeholder={m.launchCommand.join(" ")}
                value={value}
                spellCheck={false}
                onChange={(e) => {
                  const text = e.target.value;
                  setDrafts((prev) => ({ ...prev, [m.id]: text }));
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void save(m.id, value.trim() === "" ? null : value);
                  }
                }}
              />
              <button
                type="button"
                className="atlas-btn"
                disabled={value === saved}
                onClick={() => void save(m.id, value.trim() === "" ? null : value)}
              >
                Save
              </button>
              <button
                type="button"
                className="atlas-btn"
                disabled={saved === "" && value === ""}
                onClick={() => void save(m.id, null)}
              >
                Reset
              </button>
              {rowErrors[m.id] ? (
                <div className="atlas-settings-error atlas-settings-override-error">
                  {rowErrors[m.id]}
                </div>
              ) : null}
            </div>
          );
        })}
      </div>
      <div className="atlas-settings-actions">
        <button type="button" className="atlas-btn" onClick={() => void reload()}>
          Reload manifests
        </button>
        <button
          type="button"
          className="atlas-btn"
          onClick={() => void settingsClient.openDataFolder("agents").catch(() => {})}
        >
          Open user manifests folder
        </button>
        {reloadSummary ? <span className="atlas-settings-note">{reloadSummary}</span> : null}
      </div>
      {reloadErrors.length > 0 ? (
        <ul className="atlas-settings-errors">
          {reloadErrors.map((err) => (
            <li key={err.file} className="atlas-settings-error">
              {err.file}: {err.message}
            </li>
          ))}
        </ul>
      ) : null}
    </SettingsGroup>
  );
}
