import { useSettingsStore } from "../store/settingsStore";

const PREVIEW_CHARS = 200;

/** OSC 52 prompt: a program in a pane wants to write the clipboard. Deny is the default. */
export function ClipboardWriteModal() {
  const request = useSettingsStore((s) => s.clipboardRequest);
  const resolve = useSettingsStore((s) => s.resolveClipboardRequest);

  if (!request) {
    return null;
  }

  const preview = request.text.slice(0, PREVIEW_CHARS);

  return (
    <div
      className="atlas-modal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          resolve(false);
        }
      }}
    >
      <div
        className="atlas-modal atlas-modal-compact"
        role="dialog"
        aria-modal="true"
        aria-label="Allow clipboard write?"
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            resolve(false);
          }
        }}
      >
        <p className="atlas-gate-body">
          A program in this pane wants to copy text to the clipboard.
        </p>
        <pre className="atlas-paste-preview">
          {preview}
          {request.text.length > PREVIEW_CHARS ? "…" : ""}
        </pre>
        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn" onClick={() => resolve(true)}>
            Allow
          </button>
          <button
            type="button"
            className="atlas-btn atlas-btn-primary"
            ref={(el) => el?.focus()}
            onClick={() => resolve(false)}
          >
            Deny
          </button>
        </div>
      </div>
    </div>
  );
}
