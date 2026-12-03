import { useState, type ReactNode } from "react";
import { IconChevronRight } from "./AtlasIcons";

export type AtlasStatusKind = "working" | "blocked" | "done" | "idle" | "unknown";

/** AtlasKit 7px status dot (`AtlasLayout.statusDot`). */
export function StatusDot({
  status,
  size,
  title,
}: {
  status: AtlasStatusKind;
  size?: number;
  title?: string;
}) {
  return (
    <span
      className={`atlas-status-dot is-${status}`}
      style={size ? { width: size, height: size } : undefined}
      title={title ?? status}
      aria-label={status}
    />
  );
}

/** AtlasKit `KeyBadge`: 10px bold monospace pill (`AtlasRadius.xs` = 3px). */
export function KeyBadge({ shortcut }: { shortcut: string }) {
  return <kbd className="atlas-key-badge">{shortcut}</kbd>;
}

/** AtlasKit `StatusCapsule`: toolbar pill ("2 blocked · 1 done"). Renders null when both 0. */
export function StatusCapsule({
  blocked,
  done,
  onClick,
}: {
  blocked: number;
  done: number;
  onClick?: () => void;
}) {
  if (blocked <= 0 && done <= 0) {
    return null;
  }
  const parts: string[] = [];
  if (blocked > 0) parts.push(`${blocked} blocked`);
  if (done > 0) parts.push(`${done} done`);
  return (
    <button
      type="button"
      className="atlas-status-capsule"
      onClick={onClick}
      title="Jump to next blocked agent (Ctrl+Alt+B)"
    >
      <StatusDot status={blocked > 0 ? "blocked" : "done"} />
      <span>{parts.join(" · ")}</span>
    </button>
  );
}

/**
 * AtlasKit `CollapsibleSection`: rotating 9px chevron + uppercase 10px bold `section-label`
 * with remembered disclosure state in localStorage.
 */
export function CollapsibleSection({
  title,
  storageKey,
  defaultExpanded = true,
  accessory,
  children,
}: {
  title: string;
  storageKey: string;
  defaultExpanded?: boolean;
  accessory?: ReactNode;
  children: ReactNode;
}) {
  const [expanded, setExpanded] = useState<boolean>(() => {
    try {
      const saved = window.localStorage.getItem(storageKey);
      if (saved === "0") return false;
      if (saved === "1") return true;
    } catch {
      // Ignore storage access failures.
    }
    return defaultExpanded;
  });

  const toggle = () => {
    setExpanded((prev) => {
      const next = !prev;
      try {
        window.localStorage.setItem(storageKey, next ? "1" : "0");
      } catch {
        // Ignore storage access failures.
      }
      return next;
    });
  };

  return (
    <section className="atlas-collapsible">
      <div className="atlas-collapsible-header">
        <button
          type="button"
          className="atlas-collapsible-trigger"
          onClick={toggle}
          aria-expanded={expanded}
        >
          <span className={`atlas-chevron-wrap${expanded ? " is-open" : ""}`}>
            <IconChevronRight size={9} />
          </span>
          <span className="atlas-section-label">{title}</span>
        </button>
        {accessory && <div className="atlas-collapsible-accessory">{accessory}</div>}
      </div>
      {expanded && <div className="atlas-collapsible-content">{children}</div>}
    </section>
  );
}
