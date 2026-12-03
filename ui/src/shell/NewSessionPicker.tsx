import { useEffect, useRef, useState } from "react";
import { IconTerminal } from "../design/AtlasIcons";
import { KeyBadge } from "../design/AtlasPrimitives";
import { getFocusedSection, useSessionStore } from "../store/sessionStore";

/**
 * Keyboard-first shell picker styled with AtlasKit floating HUD (`radius-xl` 14px,
 * `sheet-width` 460px, `KeyBadge` shortcut pills, and `AtlasRowHighlight` selection).
 */
export function NewSessionPicker() {
  const target = useSessionStore((s) => s.newSessionTarget);
  const shells = useSessionStore((s) => s.shells);
  const lastShellId = useSessionStore((s) => s.lastShellId);
  const session = useSessionStore((s) => s.session);
  const close = useSessionStore((s) => s.closeNewSessionPicker);
  const confirm = useSessionStore((s) => s.confirmNewSession);

  const [selectedIndex, setSelectedIndex] = useState(0);
  const [cwd, setCwd] = useState("");
  const [customTitle, setCustomTitle] = useState("");
  const modalRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!target) {
      return;
    }
    const preferredIdx = Math.max(
      0,
      shells.findIndex((s) => s.id === lastShellId),
    );
    setSelectedIndex(preferredIdx);
    const section = getFocusedSection(session);
    setCwd(target.defaultCwd ?? section?.root ?? session?.defaultFolder ?? "");
    setCustomTitle("");
    requestAnimationFrame(() => modalRef.current?.focus());
  }, [target, shells, lastShellId, session]);

  if (!target) {
    return null;
  }

  const heading =
    target.kind === "slot"
      ? `New Session · Slot ${target.slot + 1}`
      : target.kind === "split"
        ? target.axis === "horizontal"
          ? "Split Right"
          : "Split Down"
        : "New Session";

  const launchIndex = (index: number) => {
    const profile = shells[index];
    if (!profile) {
      return;
    }
    void confirm({
      shellId: profile.id,
      cwd: cwd.trim() || undefined,
      customTitle: customTitle.trim() || undefined,
    });
  };

  const handleKeyDown = (event: React.KeyboardEvent) => {
    const inTextInput =
      event.target instanceof HTMLInputElement ||
      event.target instanceof HTMLTextAreaElement;

    if (event.key === "Escape") {
      event.preventDefault();
      close();
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      launchIndex(selectedIndex);
      return;
    }
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setSelectedIndex((prev) => (prev + 1) % Math.max(1, shells.length));
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      setSelectedIndex(
        (prev) => (prev - 1 + Math.max(1, shells.length)) % Math.max(1, shells.length),
      );
      return;
    }
    if (!inTextInput && event.key >= "1" && event.key <= "9") {
      const idx = Number(event.key) - 1;
      if (idx < shells.length) {
        event.preventDefault();
        launchIndex(idx);
      }
    }
  };

  return (
    <div
      className="atlas-modal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          close();
        }
      }}
    >
      <div
        ref={modalRef}
        className="atlas-modal atlas-modal-hud"
        role="dialog"
        aria-modal="true"
        aria-label={heading}
        tabIndex={-1}
        onKeyDown={handleKeyDown}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">{heading}</span>
          <span className="atlas-modal-hint">
            <KeyBadge shortcut={`1–${shells.length}`} />
            <KeyBadge shortcut="Enter" />
            <KeyBadge shortcut="Esc" />
          </span>
        </div>

        <div className="atlas-picker-list" role="listbox" aria-label="Shells">
          {shells.map((profile, idx) => {
            const active = idx === selectedIndex;
            return (
              <button
                key={profile.id}
                type="button"
                role="option"
                aria-selected={active}
                className={`atlas-picker-item${active ? " is-selected" : ""}`}
                onMouseEnter={() => setSelectedIndex(idx)}
                onClick={() => launchIndex(idx)}
              >
                <span className="atlas-picker-glyph">
                  <IconTerminal size={13} />
                </span>
                <span className="atlas-picker-main">
                  <span className="atlas-picker-name">
                    {profile.name}
                    {profile.isDefault && (
                      <span className="atlas-tag">default</span>
                    )}
                  </span>
                  <span className="atlas-picker-exec">
                    {profile.executable}
                    {profile.args.length > 0 ? ` ${profile.args.join(" ")}` : ""}
                  </span>
                </span>
                <KeyBadge shortcut={String(idx + 1)} />
              </button>
            );
          })}
        </div>

        <div className="atlas-modal-fields">
          <label className="atlas-field">
            <span className="atlas-field-label">Starting folder</span>
            <input
              type="text"
              className="atlas-input atlas-mono"
              value={cwd}
              onChange={(e) => setCwd(e.target.value)}
              placeholder="C:\Workspace"
            />
          </label>
          <label className="atlas-field">
            <span className="atlas-field-label">Name (optional)</span>
            <input
              type="text"
              className="atlas-input"
              value={customTitle}
              onChange={(e) => setCustomTitle(e.target.value)}
              placeholder="Leave blank for automatic title"
            />
          </label>
        </div>

        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn" onClick={close}>
            Cancel
          </button>
          <button
            type="button"
            className="atlas-btn atlas-btn-primary"
            onClick={() => launchIndex(selectedIndex)}
          >
            Start {shells[selectedIndex]?.name ?? "Shell"}
          </button>
        </div>
      </div>
    </div>
  );
}
