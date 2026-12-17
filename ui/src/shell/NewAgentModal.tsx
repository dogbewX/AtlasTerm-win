import { useEffect, useMemo, useRef, useState } from "react";
import { IconSparkles } from "../design/AtlasIcons";
import { KeyBadge } from "../design/AtlasPrimitives";
import { getFocusedSection, useSessionStore } from "../store/sessionStore";
import type { AgentManifest } from "../store/sessionTypes";

const PREFERRED_ORDER = [
  "claude",
  "antigravity",
  "codex",
  "gemini",
  "copilot",
  "opencode",
  "aider",
];

/** Launcher order: preferred agents first, then the rest by display name. */
export function sortAgentManifests(manifests: AgentManifest[]): AgentManifest[] {
  return [...manifests].sort((a, b) => {
    const ia = PREFERRED_ORDER.indexOf(a.id);
    const ib = PREFERRED_ORDER.indexOf(b.id);
    if (ia !== -1 && ib !== -1) return ia - ib;
    if (ia !== -1) return -1;
    if (ib !== -1) return 1;
    return a.displayName.localeCompare(b.displayName);
  });
}

/**
 * New Agent launcher sheet (`Ctrl+Alt+N`), styled with AtlasKit floating HUD tokens.
 */
export function NewAgentModal() {
  const open = useSessionStore((s) => s.newAgentModalOpen);
  const manifests = useSessionStore((s) => s.manifests);
  const shells = useSessionStore((s) => s.shells);
  const lastShellId = useSessionStore((s) => s.lastShellId);
  const session = useSessionStore((s) => s.session);
  const setOpen = useSessionStore((s) => s.setNewAgentModalOpen);
  const launchAgent = useSessionStore((s) => s.launchAgent);

  const sortedManifests = useMemo(() => sortAgentManifests(manifests), [manifests]);

  const [selectedId, setSelectedId] = useState("claude");
  const [sectionId, setSectionId] = useState("");
  const [shellId, setShellId] = useState("");
  const [placement, setPlacement] = useState<"tab" | "splitRight">("tab");
  const [initialPrompt, setInitialPrompt] = useState("");
  const promptRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!open) {
      return;
    }
    const section = getFocusedSection(session);
    setSectionId(section?.id ?? session?.workspaces[0]?.id ?? "");
    setShellId(lastShellId ?? shells[0]?.id ?? "");
    if (sortedManifests.length > 0 && !sortedManifests.some((m) => m.id === selectedId)) {
      setSelectedId(sortedManifests[0].id);
    }
    setPlacement("tab");
    setInitialPrompt("");
    requestAnimationFrame(() => promptRef.current?.focus());
  }, [open, session, shells, lastShellId, sortedManifests, selectedId]);

  if (!open) {
    return null;
  }

  const chosen = sortedManifests.find((m) => m.id === selectedId) ?? sortedManifests[0];

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    if (!chosen) return;
    void launchAgent({
      manifestId: chosen.id,
      sectionId: sectionId || undefined,
      placement,
      shellId: shellId || undefined,
      initialPrompt: initialPrompt.trim() || undefined,
    });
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
        className="atlas-modal"
        role="dialog"
        aria-modal="true"
        aria-label="New Agent"
        onSubmit={handleSubmit}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            setOpen(false);
          }
        }}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">New Agent</span>
          <span className="atlas-modal-hint">
            <KeyBadge shortcut="Enter" />
            <KeyBadge shortcut="Esc" />
          </span>
        </div>

        <div className="atlas-agent-grid" role="listbox" aria-label="Agent kinds">
          {sortedManifests.map((manifest) => {
            const active = chosen?.id === manifest.id;
            return (
              <button
                key={manifest.id}
                type="button"
                role="option"
                aria-selected={active}
                className={`atlas-agent-tile${active ? " is-selected" : ""}`}
                onClick={() => setSelectedId(manifest.id)}
              >
                <span className="atlas-agent-tile-head">
                  <IconSparkles size={12} />
                  <span>{manifest.displayName}</span>
                </span>
                <span className="atlas-agent-tile-cmd">
                  {manifest.launchCommand.join(" ")}
                </span>
              </button>
            );
          })}
        </div>

        <div className="atlas-modal-fields">
          <div className="atlas-modal-row-2">
            <label className="atlas-field">
              <span className="atlas-field-label">Section</span>
              <select
                className="atlas-input"
                value={sectionId}
                onChange={(e) => setSectionId(e.target.value)}
              >
                {session?.workspaces.map((ws) => (
                  <option key={ws.id} value={ws.id}>
                    {ws.name}
                  </option>
                ))}
              </select>
            </label>

            <label className="atlas-field">
              <span className="atlas-field-label">Shell</span>
              <select
                className="atlas-input"
                value={shellId}
                onChange={(e) => setShellId(e.target.value)}
              >
                {shells.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
              </select>
            </label>
          </div>

          <div className="atlas-field">
            <span className="atlas-field-label">Open in</span>
            <div className="atlas-control-group atlas-placement-group">
              <button
                type="button"
                className={`atlas-placement-btn${placement === "tab" ? " is-active" : ""}`}
                onClick={() => setPlacement("tab")}
              >
                New tab
              </button>
              <button
                type="button"
                className={`atlas-placement-btn${placement === "splitRight" ? " is-active" : ""}`}
                onClick={() => setPlacement("splitRight")}
              >
                Split right
              </button>
            </div>
          </div>

          <label className="atlas-field">
            <span className="atlas-field-label">Initial prompt (optional)</span>
            <input
              ref={promptRef}
              type="text"
              className="atlas-input"
              value={initialPrompt}
              onChange={(e) => setInitialPrompt(e.target.value)}
              placeholder="Sent after the agent starts"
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
            disabled={!chosen}
          >
            Launch {chosen?.displayName ?? "Agent"}
          </button>
        </div>
      </form>
    </div>
  );
}
