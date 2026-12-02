import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface BootstrapInfo {
  appName: string;
  version: string;
  defaultShell: string;
  dataDir: string;
  pipePath: string;
  manifestCount: number;
}

export function App() {
  const [info, setInfo] = useState<BootstrapInfo | null>(null);

  useEffect(() => {
    invoke<BootstrapInfo>("get_bootstrap_info")
      .then(setInfo)
      .catch(() => {
        // Running standalone in Vite browser without Tauri runtime
      });
  }, []);

  return (
    <div className="atlas-shell">
      <header className="atlas-toolbar">
        <span className="atlas-title">AtlasTerm for Windows</span>
        <span className="atlas-status-pill">Phase 1 scaffold ready</span>
      </header>
      <main className="atlas-workspace">
        <aside className="atlas-sidebar">
          <div className="atlas-section-header">SECTIONS</div>
          <div className="atlas-muted">Ready for Phase 1 ConPTY pane wiring</div>
        </aside>
        <section className="atlas-pane-area">
          <div className="atlas-bootstrap-card">
            <h2>Workspace Initialized</h2>
            <p>
              Rust + Tauri v2 + React + xterm.js workspace is configured. See{" "}
              <code>docs/ARCHITECTURE.md</code> for the 6-phase build plan.
            </p>
            {info && (
              <dl className="atlas-meta">
                <dt>Version</dt>
                <dd>{info.version}</dd>
                <dt>Default Shell</dt>
                <dd>{info.defaultShell}</dd>
                <dt>Data Dir</dt>
                <dd>{info.dataDir}</dd>
                <dt>IPC Pipe</dt>
                <dd>{info.pipePath}</dd>
                <dt>Agent Manifests</dt>
                <dd>{info.manifestCount}</dd>
              </dl>
            )}
          </div>
        </section>
      </main>
    </div>
  );
}
