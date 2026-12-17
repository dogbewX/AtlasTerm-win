import { useEffect } from "react";
import { sessionClient } from "../store/SessionClient";
import { useSessionStore } from "../store/sessionStore";

/** Window event the Sidebar listens for to start an inline section rename. */
export const RENAME_SECTION_EVENT = "atlas:rename-section";

/** Right-click menu for a Sidebar section row. Mounted once in App. */
export function SectionContextMenu() {
  const menu = useSessionStore((s) => s.sectionContextMenu);
  const session = useSessionStore((s) => s.session);
  const setMenu = useSessionStore((s) => s.setSectionContextMenu);
  const openNewWorktreeModal = useSessionStore((s) => s.openNewWorktreeModal);
  const openRemoveWorktreeModal = useSessionStore((s) => s.openRemoveWorktreeModal);

  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [menu, setMenu]);

  if (!menu) {
    return null;
  }

  const section = session?.workspaces.find((w) => w.id === menu.sectionId) ?? null;
  if (!section) {
    return null;
  }

  const run = (fn: () => void) => {
    setMenu(null);
    fn();
  };

  return (
    <div
      className="atlas-context-menu"
      style={{ position: "fixed", left: menu.x, top: menu.y }}
      role="menu"
      onMouseDown={(e) => e.stopPropagation()}
    >
      <button
        type="button"
        className="atlas-menu-item"
        onClick={() =>
          run(() =>
            window.dispatchEvent(new CustomEvent(RENAME_SECTION_EVENT, { detail: section.id })),
          )
        }
      >
        <span>Rename…</span>
      </button>
      <div className="atlas-menu-sep" />
      <button
        type="button"
        className="atlas-menu-item"
        disabled={!section.repoRoot}
        onClick={() => openNewWorktreeModal(section.id)}
      >
        <span>New Worktree…</span>
        <span className="atlas-menu-kbd">Ctrl+Alt+G</span>
      </button>
      {section.isWorktree && (
        <button
          type="button"
          className="atlas-menu-item atlas-menu-danger"
          onClick={() => openRemoveWorktreeModal(section.id)}
        >
          <span>Remove Worktree…</span>
        </button>
      )}
      <div className="atlas-menu-sep" />
      <button
        type="button"
        className="atlas-menu-item"
        onClick={() =>
          run(() => {
            void sessionClient
              .worktreeReveal(section.root)
              .catch((error: unknown) => console.warn("worktree: reveal failed", error));
          })
        }
      >
        <span>Reveal in File Explorer</span>
      </button>
    </div>
  );
}
