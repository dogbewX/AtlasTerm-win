import { useState } from "react";
import { useSessionStore } from "../store/sessionStore";
import { countPasteLines, flattenPasteToOneLine } from "../terminal/PasteEncoder";
import { terminalManager } from "../terminal/TerminalManager";

export function MultilinePasteModal() {
  const prompt = useSessionStore((s) => s.multilinePaste);
  const setPrompt = useSessionStore((s) => s.setMultilinePaste);
  const [dontAskAgain, setDontAskAgain] = useState(false);

  if (!prompt) {
    return null;
  }

  const lineCount = countPasteLines(prompt.text);
  const preview = prompt.text.slice(0, 400);

  const finish = (textToPaste: string | null) => {
    if (dontAskAgain) {
      terminalManager.setMousePreferences({ warnOnMultilinePaste: false });
    }
    setDontAskAgain(false);
    setPrompt(null);
    if (textToPaste !== null) {
      terminalManager.commitPaste(prompt.paneId, textToPaste);
    } else {
      terminalManager.focus(prompt.paneId);
    }
  };

  return (
    <div
      className="atlas-modal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          finish(null);
        }
      }}
    >
      <div
        className="atlas-modal atlas-modal-compact"
        role="dialog"
        aria-modal="true"
        aria-label={`Paste ${lineCount} lines?`}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            finish(null);
          }
        }}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">Paste {lineCount} lines?</span>
        </div>
        <pre className="atlas-paste-preview">
          {preview}
          {prompt.text.length > 400 ? "\n..." : ""}
        </pre>
        <label className="atlas-checkbox-row">
          <input
            type="checkbox"
            checked={dontAskAgain}
            onChange={(e) => setDontAskAgain(e.target.checked)}
          />
          <span>Don&apos;t ask again</span>
        </label>
        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn" onClick={() => finish(null)}>
            Cancel
          </button>
          <button
            type="button"
            className="atlas-btn"
            onClick={() => finish(flattenPasteToOneLine(prompt.text))}
          >
            Paste as one line
          </button>
          <button
            type="button"
            className="atlas-btn atlas-btn-primary"
            onClick={() => finish(prompt.text)}
          >
            Paste
          </button>
        </div>
      </div>
    </div>
  );
}
