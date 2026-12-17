import { updateBannerText } from "../settings/settingsModel";
import { useSettingsStore } from "../store/settingsStore";

/** 28px update notice above the tab bar. Never takes focus and never overlays the terminal. */
export function UpdateBanner() {
  const notice = useSettingsStore((s) => s.updateNotice);
  const dismissed = useSettingsStore((s) => s.bannerDismissed);
  const skipped = useSettingsStore((s) => s.config.update_skipped_version);
  const downloadUpdate = useSettingsStore((s) => s.downloadUpdate);
  const dismissBanner = useSettingsStore((s) => s.dismissBanner);

  if (
    !notice ||
    notice.presentation !== "banner" ||
    dismissed ||
    notice.info.version === skipped
  ) {
    return null;
  }

  return (
    <div className="atlas-update-banner" role="status">
      <span className="atlas-update-banner-text">{updateBannerText(notice.info.version)}</span>
      <button
        type="button"
        className="atlas-update-banner-btn"
        tabIndex={-1}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => void downloadUpdate()}
      >
        Download
      </button>
      <button
        type="button"
        className="atlas-update-banner-close"
        aria-label="Dismiss until next launch"
        title="Dismiss until next launch"
        tabIndex={-1}
        onMouseDown={(e) => e.preventDefault()}
        onClick={dismissBanner}
      >
        ×
      </button>
    </div>
  );
}
