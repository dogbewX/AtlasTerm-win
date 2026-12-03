import { useEffect, useRef, useState } from "react";
import { useSessionStore } from "../store/sessionStore";

export function NewSectionModal() {
  const open = useSessionStore((s) => s.newSectionModalOpen);
  const session = useSessionStore((s) => s.session);
  const setOpen = useSessionStore((s) => s.setNewSectionModalOpen);
  const createSection = useSessionStore((s) => s.createSection);

  const [name, setName] = useState("");
  const [folder, setFolder] = useState("");
  const nameRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!open) {
      return;
    }
    setName("");
    setFolder(session?.defaultFolder ?? "");
    requestAnimationFrame(() => nameRef.current?.focus());
  }, [open, session]);

  if (!open) {
    return null;
  }

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    const trimmed = name.trim();
    if (!trimmed) {
      return;
    }
    setOpen(false);
    void createSection(trimmed, folder.trim() || undefined);
  };

  return (
    <div
      className="atlas-modal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          setOpen(false);
        }
      }}
    >
      <form
        className="atlas-modal atlas-modal-compact"
        role="dialog"
        aria-modal="true"
        aria-label="New Section"
        onSubmit={handleSubmit}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            setOpen(false);
          }
        }}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">New Section</span>
        </div>

        <div className="atlas-modal-fields">
          <label className="atlas-field">
            <span className="atlas-field-label">Name</span>
            <input
              ref={nameRef}
              type="text"
              className="atlas-input"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="e.g. Backend, Worktree, Scratch"
              required
            />
          </label>
          <label className="atlas-field">
            <span className="atlas-field-label">Default folder</span>
            <input
              type="text"
              className="atlas-input"
              value={folder}
              onChange={(e) => setFolder(e.target.value)}
              placeholder="C:\Workspace"
            />
          </label>
        </div>

        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn" onClick={() => setOpen(false)}>
            Cancel
          </button>
          <button
            type="submit"
            className="atlas-btn atlas-btn-primary"
            disabled={!name.trim()}
          >
            Create
          </button>
        </div>
      </form>
    </div>
  );
}
