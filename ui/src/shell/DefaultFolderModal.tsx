import { useEffect, useRef, useState } from "react";
import { useSettingsStore } from "../store/settingsStore";

/** First-launch prompt for the folder new workspaces and shells start in. */
export function DefaultFolderModal() {
  const pickDefaultFolder = useSettingsStore((s) => s.pickDefaultFolder);
  const setDefaultFolder = useSettingsStore((s) => s.setDefaultFolder);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const useHomeRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    useHomeRef.current?.focus();
  }, []);

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="atlas-modal-backdrop atlas-gate-backdrop">
      <div
        className="atlas-modal atlas-modal-compact"
        role="dialog"
        aria-modal="true"
        aria-label="Choose the folder AtlasTerm starts in"
        onKeyDown={(e) => {
          if (e.key === "Enter" && !busy && e.target === e.currentTarget) {
            e.preventDefault();
            void run(() => setDefaultFolder(null));
          }
        }}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">Choose the folder AtlasTerm starts in</span>
        </div>
        <div className="atlas-modal-body">
          <p className="atlas-gate-body">
            New workspaces and shells open here. Change it later in Settings.
          </p>
          {error && <div className="atlas-gate-error">{error}</div>}
        </div>
        <div className="atlas-modal-footer">
          <button
            type="button"
            className="atlas-btn"
            disabled={busy}
            onClick={() => void run(() => pickDefaultFolder())}
          >
            Choose…
          </button>
          <button
            ref={useHomeRef}
            type="button"
            className="atlas-btn atlas-btn-primary"
            disabled={busy}
            onClick={() => void run(() => setDefaultFolder(null))}
          >
            Use Home
          </button>
        </div>
      </div>
    </div>
  );
}
