import { useSettingsStore } from "../store/settingsStore";

/** About AtlasTerm: version, the suite EULA and third-party acknowledgements. */
export function AboutModal() {
  const open = useSettingsStore((s) => s.aboutOpen);
  const eulaInfo = useSettingsStore((s) => s.eulaInfo);
  const closeAbout = useSettingsStore((s) => s.closeAbout);

  if (!open) {
    return null;
  }

  return (
    <div
      className="atlas-modal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          closeAbout();
        }
      }}
    >
      <div
        className="atlas-modal atlas-gate-modal"
        role="dialog"
        aria-modal="true"
        aria-label="About AtlasTerm"
        tabIndex={-1}
        ref={(el) => el?.focus()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            closeAbout();
          }
        }}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">
            AtlasTerm {eulaInfo?.app_version ?? ""}
          </span>
        </div>
        <pre className="atlas-eula-text atlas-eula-text-short" tabIndex={0}>
          {eulaInfo ? eulaInfo.text : "Loading…"}
        </pre>
        <div className="atlas-about-acks">
          <div className="atlas-about-acks-title">Acknowledgements</div>
          <ul className="atlas-about-acks-list">
            {(eulaInfo?.acknowledgements ?? []).map((ack) => (
              <li key={ack.name}>
                {ack.name} · {ack.licence} · {ack.url}
              </li>
            ))}
          </ul>
        </div>
        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn atlas-btn-primary" onClick={closeAbout}>
            Close
          </button>
        </div>
      </div>
    </div>
  );
}
