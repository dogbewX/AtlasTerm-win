import { useEffect, useState } from "react";
import { KeyBadge } from "../design/AtlasPrimitives";
import { sessionClient } from "../store/SessionClient";
import { useSessionStore } from "../store/sessionStore";
import type { GitStatus } from "../store/sessionTypes";
import { formatDirty } from "./worktreeModel";

function errorMessage(error: unknown): string {
  if (error instanceof Error) return error.message;
  return String(error);
}

/**
 * Remove Worktree confirmation. Unlinks bootstrap links, runs `git worktree remove`
 * and closes the section; the branch is always kept.
 */
export function RemoveWorktreeModal() {
  const sectionId = useSessionStore((s) => s.removeWorktreeSectionId);
  const session = useSessionStore((s) => s.session);
  const close = useSessionStore((s) => s.closeRemoveWorktreeModal);
  const removeWorktree = useSessionStore((s) => s.removeWorktree);

  const section = session?.workspaces.find((w) => w.id === sectionId) ?? null;
  const root = section?.root ?? null;

  const [status, setStatus] = useState<GitStatus | null>(null);
  const [loading, setLoading] = useState(false);
  const [force, setForce] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setForce(false);
    setRemoving(false);
    setError(null);
    setStatus(null);
    if (!sectionId || !root) return;
    let cancelled = false;
    setLoading(true);
    void sessionClient
      .worktreeStatus(root)
      .then((s) => {
        if (!cancelled) setStatus(s);
      })
      .catch(() => {
        if (!cancelled) setStatus(null);
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [sectionId, root]);

  if (!sectionId || !section) {
    return null;
  }

  const dirtyCount = status?.dirtyCount ?? 0;
  const dirty = dirtyCount > 0;
  const blocked = loading || removing || (dirty && !force);

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    if (blocked) return;
    setRemoving(true);
    setError(null);
    removeWorktree({ sectionId: section.id, force }).catch((err: unknown) => {
      const message = errorMessage(err);
      // `dirty:` means uncommitted changes appeared; keep the modal open so
      // the user can check Force and retry.
      setError(
        message.startsWith("dirty:")
          ? `${message.slice("dirty:".length).trim() || "Uncommitted changes"}. Check Force to discard them.`
          : message,
      );
      setRemoving(false);
    });
  };

  return (
    <div
      className="atlas-modal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !removing) {
          close();
        }
      }}
    >
      <form
        className="atlas-modal atlas-worktree-modal"
        role="dialog"
        aria-modal="true"
        aria-label="Remove Worktree"
        onSubmit={handleSubmit}
        onKeyDown={(e) => {
          if (e.key === "Escape" && !removing) {
            e.preventDefault();
            close();
          }
        }}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">Remove Worktree</span>
          <span className="atlas-modal-hint">
            <KeyBadge shortcut="Enter" />
            <KeyBadge shortcut="Esc" />
          </span>
        </div>

        <div className="atlas-modal-fields">
          <div className="atlas-worktree-facts">
            <div className="atlas-field-row">
              <div className="atlas-field-row-label">Path</div>
              <div className="atlas-field-row-value atlas-mono" title={section.root}>
                {section.root}
              </div>
            </div>
            <div className="atlas-field-row">
              <div className="atlas-field-row-label">Branch</div>
              <div className="atlas-field-row-value atlas-mono">
                {status?.branch ?? section.branch ?? "—"}
              </div>
            </div>
            <div className="atlas-field-row">
              <div className="atlas-field-row-label">Changes</div>
              <div className="atlas-field-row-value">
                {loading ? "Checking…" : status ? formatDirty(dirtyCount) : "Unknown"}
              </div>
            </div>
            <div className="atlas-field-row">
              <div className="atlas-field-row-label">Ahead</div>
              <div className="atlas-field-row-value">
                {status
                  ? status.upstream
                    ? `${status.ahead} commit${status.ahead === 1 ? "" : "s"}`
                    : "No upstream"
                  : "—"}
              </div>
            </div>
          </div>

          <div className="atlas-worktree-note">
            Panes in this section are closed. The branch is kept.
          </div>

          <label className="atlas-checkbox-label">
            <input
              type="checkbox"
              checked={force}
              disabled={removing}
              onChange={(e) => setForce(e.target.checked)}
            />
            <span>Force (discard uncommitted changes)</span>
          </label>

          {error && (
            <div className="atlas-modal-error" role="alert">
              {error}
            </div>
          )}
        </div>

        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn" disabled={removing} onClick={close}>
            Cancel
          </button>
          <button type="submit" className="atlas-btn atlas-btn-danger" disabled={blocked}>
            {removing ? "Removing…" : "Remove"}
          </button>
        </div>
      </form>
    </div>
  );
}
