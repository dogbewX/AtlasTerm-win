import { useEffect, useRef, useState } from "react";
import { useSettingsStore } from "../store/settingsStore";

/**
 * First-run Atlas Suite EULA gate. The main window renders only this until the agreement
 * is accepted, so no shell is spawned before then.
 */
export function LicenseGateModal() {
  const eulaInfo = useSettingsStore((s) => s.eulaInfo);
  const loadEulaInfo = useSettingsStore((s) => s.loadEulaInfo);
  const acceptEula = useSettingsStore((s) => s.acceptEula);
  const quit = useSettingsStore((s) => s.quit);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const dialogRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    void loadEulaInfo();
    dialogRef.current?.focus();
  }, [loadEulaInfo]);

  const onAgree = async () => {
    setBusy(true);
    setError(null);
    try {
      await acceptEula();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setBusy(false);
    }
  };

  return (
    <div className="atlas-modal-backdrop atlas-gate-backdrop">
      <div
        ref={dialogRef}
        className="atlas-modal atlas-gate-modal"
        role="dialog"
        aria-modal="true"
        aria-label="Atlas Suite License Agreement"
        tabIndex={-1}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            void quit();
          }
        }}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">Atlas Suite License Agreement</span>
        </div>
        <pre className="atlas-eula-text" tabIndex={0}>
          {eulaInfo ? eulaInfo.text : "Loading…"}
        </pre>
        {error && <div className="atlas-gate-error">{error}</div>}
        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn" onClick={() => void quit()}>
            Quit
          </button>
          <button
            type="button"
            className="atlas-btn atlas-btn-primary"
            disabled={busy || !eulaInfo}
            onClick={() => void onAgree()}
          >
            Agree
          </button>
        </div>
      </div>
    </div>
  );
}
