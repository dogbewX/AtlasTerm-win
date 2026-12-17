import { useEffect, useMemo, useRef, useState } from "react";
import { KeyBadge } from "../design/AtlasPrimitives";
import { sessionClient } from "../store/SessionClient";
import { getFocusedSection, useSessionStore } from "../store/sessionStore";
import type { BootstrapPreview, BootstrapSkipReason } from "../store/sessionTypes";
import { sortAgentManifests } from "./NewAgentModal";
import {
  bootstrapRequestFlag,
  repoKey,
  repoSectionsForPicker,
  suggestBranchName,
} from "./worktreeModel";

const NO_CONFIG_TITLE = "No .atlasterm.yaml or .aifactory/project.yaml worktree: section";

const SKIP_REASON_LABEL: Record<BootstrapSkipReason, string> = {
  escapesRepo: "escapes repo",
  sourceMissing: "source missing",
  destinationExists: "destination exists",
};

function errorMessage(error: unknown): string {
  if (error instanceof Error) return error.message;
  return String(error);
}

/**
 * New Worktree sheet (`Ctrl+Alt+G`): creates a managed git worktree, optionally
 * bootstraps it from `.atlasterm.yaml`, and opens it as a new section.
 */
export function NewWorktreeModal() {
  const modal = useSessionStore((s) => s.newWorktreeModal);
  const session = useSessionStore((s) => s.session);
  const manifests = useSessionStore((s) => s.manifests);
  const shells = useSessionStore((s) => s.shells);
  const lastShellId = useSessionStore((s) => s.lastShellId);
  const close = useSessionStore((s) => s.closeNewWorktreeModal);
  const createWorktree = useSessionStore((s) => s.createWorktree);

  const open = modal !== null;
  const repoSections = useMemo(() => repoSectionsForPicker(session), [session]);
  const sortedManifests = useMemo(() => sortAgentManifests(manifests), [manifests]);

  const [repoSectionId, setRepoSectionId] = useState("");
  const [branch, setBranch] = useState("");
  const [branchEdited, setBranchEdited] = useState(false);
  const [base, setBase] = useState("");
  const [agentId, setAgentId] = useState("");
  const [shellId, setShellId] = useState("");
  const [bootstrap, setBootstrap] = useState(false);
  const [preview, setPreview] = useState<BootstrapPreview | null>(null);
  const [previewOpen, setPreviewOpen] = useState(false);
  const [creating, setCreating] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const branchRef = useRef<HTMLInputElement | null>(null);

  const repoSection = repoSections.find((s) => s.id === repoSectionId) ?? null;
  const repoRoot = repoSection?.repoRoot ?? null;
  const hasConfig = Boolean(preview?.config);

  // Reset the form each time the modal opens.
  useEffect(() => {
    if (!modal) return;
    const sections = repoSectionsForPicker(useSessionStore.getState().session);
    const state = useSessionStore.getState();
    const hinted =
      state.session?.workspaces.find((w) => w.id === modal.repoSectionId) ??
      getFocusedSection(state.session);
    const initial =
      (hinted?.repoRoot &&
        sections.find((s) => repoKey(s.repoRoot ?? "") === repoKey(hinted.repoRoot ?? ""))) ||
      sections[0] ||
      null;
    const defaultAgent = state.manifests.some((m) => m.id === "claude") ? "claude" : "";
    setRepoSectionId(initial?.id ?? "");
    setBase(initial?.branch ?? "");
    setAgentId(defaultAgent);
    setBranch(suggestBranchName(defaultAgent || null, new Date()));
    setBranchEdited(false);
    setShellId(state.lastShellId ?? state.shells[0]?.id ?? "");
    setBootstrap(false);
    setPreview(null);
    setPreviewOpen(false);
    setCreating(false);
    setError(null);
    requestAnimationFrame(() => branchRef.current?.select());
  }, [modal]);

  // Load the bootstrap preview for the chosen repo and branch.
  useEffect(() => {
    if (!open || !repoRoot || !branch.trim()) {
      setPreview(null);
      return;
    }
    let cancelled = false;
    const handle = setTimeout(() => {
      void sessionClient
        .worktreeBootstrapPreview(repoRoot, branch.trim())
        .then((p) => {
          if (!cancelled) setPreview(p);
        })
        .catch(() => {
          if (!cancelled) setPreview(null);
        });
    }, 200);
    return () => {
      cancelled = true;
      clearTimeout(handle);
    };
  }, [open, repoRoot, branch]);

  // Bootstrap is on by default whenever a config exists.
  useEffect(() => {
    setBootstrap(hasConfig);
  }, [hasConfig, repoRoot]);

  if (!modal) {
    return null;
  }

  const onAgentChange = (id: string) => {
    setAgentId(id);
    if (!branchEdited) {
      setBranch(suggestBranchName(id || null, new Date()));
    }
  };

  const onRepoChange = (id: string) => {
    setRepoSectionId(id);
    const next = repoSections.find((s) => s.id === id);
    setBase(next?.branch ?? "");
  };

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    if (!repoRoot || !branch.trim() || creating) return;
    setCreating(true);
    setError(null);
    createWorktree({
      repo: repoRoot,
      branch: branch.trim(),
      base: base.trim() || null,
      bootstrap: bootstrapRequestFlag(preview, bootstrap),
      agent: agentId || null,
      shellId: shellId || lastShellId || null,
    }).catch((err: unknown) => {
      setError(errorMessage(err));
      setCreating(false);
    });
  };

  const actions = preview?.plan.actions ?? [];
  const config = preview?.config ?? null;
  const envKeys = config ? Object.keys(config.env) : [];

  return (
    <div
      className="atlas-modal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !creating) {
          close();
        }
      }}
    >
      <form
        className="atlas-modal atlas-worktree-modal"
        role="dialog"
        aria-modal="true"
        aria-label="New Worktree"
        onSubmit={handleSubmit}
        onKeyDown={(e) => {
          if (e.key === "Escape" && !creating) {
            e.preventDefault();
            close();
          }
        }}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">New Worktree</span>
          <span className="atlas-modal-hint">
            <KeyBadge shortcut="Enter" />
            <KeyBadge shortcut="Esc" />
          </span>
        </div>

        <div className="atlas-modal-fields">
          <label className="atlas-field">
            <span className="atlas-field-label">Repository</span>
            <select
              className="atlas-input"
              value={repoSectionId}
              onChange={(e) => onRepoChange(e.target.value)}
              disabled={repoSections.length === 0}
            >
              {repoSections.length === 0 && <option value="">No git repository open</option>}
              {repoSections.map((ws) => (
                <option key={ws.id} value={ws.id} title={ws.repoRoot ?? undefined}>
                  {ws.name} · {ws.repoRoot}
                </option>
              ))}
            </select>
          </label>

          <div className="atlas-modal-row-2">
            <label className="atlas-field">
              <span className="atlas-field-label">Branch</span>
              <input
                ref={branchRef}
                type="text"
                className="atlas-input atlas-mono"
                value={branch}
                spellCheck={false}
                onChange={(e) => {
                  setBranch(e.target.value);
                  setBranchEdited(true);
                }}
              />
            </label>
            <label className="atlas-field">
              <span className="atlas-field-label">Base branch</span>
              <input
                type="text"
                className="atlas-input atlas-mono"
                value={base}
                spellCheck={false}
                placeholder="HEAD"
                onChange={(e) => setBase(e.target.value)}
              />
            </label>
          </div>

          <div className="atlas-modal-row-2">
            <label className="atlas-field">
              <span className="atlas-field-label">Launch agent</span>
              <select
                className="atlas-input"
                value={agentId}
                onChange={(e) => onAgentChange(e.target.value)}
              >
                <option value="">None (plain shell)</option>
                {sortedManifests.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.displayName}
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
            <div className="atlas-worktree-bootstrap-row">
              <label
                className={`atlas-checkbox-label${hasConfig ? "" : " is-disabled"}`}
                title={hasConfig ? config?.source : NO_CONFIG_TITLE}
              >
                <input
                  type="checkbox"
                  checked={hasConfig && bootstrap}
                  disabled={!hasConfig}
                  onChange={(e) => setBootstrap(e.target.checked)}
                />
                <span>Bootstrap from .atlasterm.yaml</span>
              </label>
              {hasConfig && (
                <button
                  type="button"
                  className="atlas-link-btn"
                  aria-expanded={previewOpen}
                  onClick={() => setPreviewOpen((v) => !v)}
                >
                  {previewOpen ? "Hide preview" : "Show preview"}
                </button>
              )}
            </div>
            {preview && (
              <div className="atlas-worktree-dest atlas-mono" title={preview.destination}>
                {preview.destination}
              </div>
            )}
            {hasConfig && previewOpen && (
              <ul className="atlas-worktree-preview" aria-label="Bootstrap preview">
                {actions.length === 0 && envKeys.length === 0 && (
                  <li className="atlas-worktree-preview-empty">Nothing to do</li>
                )}
                {actions.map((action, idx) => {
                  if ("copy" in action) {
                    return (
                      <li key={idx}>
                        <span className="atlas-worktree-preview-kind">copy</span>
                        <span className="atlas-mono">{action.copy.dst}</span>
                      </li>
                    );
                  }
                  if ("link" in action) {
                    return (
                      <li key={idx}>
                        <span className="atlas-worktree-preview-kind">link</span>
                        <span className="atlas-mono">{action.link.dst}</span>
                      </li>
                    );
                  }
                  if ("setup" in action) {
                    return (
                      <li key={idx}>
                        <span className="atlas-worktree-preview-kind">setup</span>
                        <span className="atlas-mono">{action.setup}</span>
                      </li>
                    );
                  }
                  return (
                    <li key={idx} className="is-skip">
                      <span className="atlas-worktree-preview-kind">skip</span>
                      <span className="atlas-mono">{action.skip.path}</span>
                      <span className="atlas-worktree-preview-reason">
                        {SKIP_REASON_LABEL[action.skip.reason] ?? action.skip.reason}
                      </span>
                    </li>
                  );
                })}
                {envKeys.length > 0 && (
                  <li>
                    <span className="atlas-worktree-preview-kind">env</span>
                    <span className="atlas-mono">{envKeys.join(", ")}</span>
                  </li>
                )}
                {config?.warnings.map((w, idx) => (
                  <li key={`w${idx}`} className="is-skip">
                    <span className="atlas-worktree-preview-kind">warn</span>
                    <span>{w}</span>
                  </li>
                ))}
              </ul>
            )}
          </div>

          {error && (
            <div className="atlas-modal-error" role="alert">
              {error}
            </div>
          )}
        </div>

        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn" disabled={creating} onClick={close}>
            Cancel
          </button>
          <button
            type="submit"
            className="atlas-btn atlas-btn-primary"
            disabled={creating || !repoRoot || !branch.trim()}
          >
            {creating ? "Creating…" : "Create"}
          </button>
        </div>
      </form>
    </div>
  );
}
