import { updateDialogText } from "../settings/settingsModel";
import { useSettingsStore } from "../store/settingsStore";

/** "AtlasTerm <version> is available": Download (default), Later, Skip This Version. */
export function UpdateDialog() {
  const info = useSettingsStore((s) => s.updateDialog);
  const downloadUpdate = useSettingsStore((s) => s.downloadUpdate);
  const remindLater = useSettingsStore((s) => s.remindLater);
  const skipVersion = useSettingsStore((s) => s.skipVersion);

  if (!info) {
    return null;
  }

  const { title, body } = updateDialogText(info);

  return (
    <div className="atlas-modal-backdrop">
      <div
        className="atlas-modal atlas-modal-compact"
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            void remindLater();
          }
        }}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">{title}</span>
        </div>
        <p className="atlas-gate-body">{body}</p>
        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn" onClick={() => void skipVersion()}>
            Skip This Version
          </button>
          <button type="button" className="atlas-btn" onClick={() => void remindLater()}>
            Later
          </button>
          <button
            type="button"
            className="atlas-btn atlas-btn-primary"
            ref={(el) => el?.focus()}
            onClick={() => void downloadUpdate()}
          >
            Download
          </button>
        </div>
      </div>
    </div>
  );
}
