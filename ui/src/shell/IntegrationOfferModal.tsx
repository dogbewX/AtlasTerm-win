import { useEffect, useRef, useState } from "react";
import { integrationClient } from "../store/SessionClient";
import { useSessionStore } from "../store/sessionStore";
import { initialTicked, kindsToInstall, offerRows } from "./integrationOffer";

export function IntegrationOfferModal() {
  const offer = useSessionStore((s) => s.integrationOffer);
  const manifests = useSessionStore((s) => s.manifests);
  const setOffer = useSessionStore((s) => s.setIntegrationOffer);

  const [ticked, setTicked] = useState<Set<string>>(new Set());
  const [showPath, setShowPath] = useState(false);
  const [addToPath, setAddToPath] = useState(true);
  const [installing, setInstalling] = useState(false);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [pathError, setPathError] = useState<string | null>(null);
  const formRef = useRef<HTMLFormElement | null>(null);

  useEffect(() => {
    if (!offer) {
      return;
    }
    setTicked(new Set(initialTicked(offer)));
    setErrors({});
    setPathError(null);
    setInstalling(false);
    setShowPath(false);
    setAddToPath(true);
    let cancelled = false;
    integrationClient
      .pathStatus()
      .then((status) => {
        if (!cancelled && status && !status.onPath) {
          setShowPath(true);
        }
      })
      .catch(() => undefined);
    requestAnimationFrame(() => formRef.current?.focus());
    return () => {
      cancelled = true;
    };
  }, [offer]);

  if (!offer) {
    return null;
  }

  const offeredKinds = offer.map((status) => status.kind);
  const rows = offerRows(offer, manifests);

  const markOffered = () => integrationClient.markOffered(offeredKinds).catch((error: unknown) => console.warn("integrations: mark offered failed", error));

  const dismiss = () => {
    if (installing) {
      return;
    }
    void markOffered();
    setOffer(null);
  };

  const install = async () => {
    if (installing) {
      return;
    }
    setInstalling(true);
    setErrors({});
    setPathError(null);
    await markOffered();
    const nextErrors: Record<string, string> = {};
    let nextPathError: string | null = null;
    const kinds = kindsToInstall(offer, ticked);
    if (kinds.length > 0) {
      try {
        const results = await integrationClient.install(kinds);
        for (const result of results) {
          if (!result.ok) {
            nextErrors[result.kind] = result.message;
          }
        }
      } catch (error) {
        for (const kind of kinds) {
          nextErrors[kind] = String(error);
        }
      }
    }
    if (showPath && addToPath) {
      try {
        await integrationClient.pathInstall();
      } catch (error) {
        nextPathError = String(error);
      }
    }
    setInstalling(false);
    if (Object.keys(nextErrors).length === 0 && !nextPathError) {
      setOffer(null);
      return;
    }
    setErrors(nextErrors);
    setPathError(nextPathError);
  };

  const toggle = (kind: string, checked: boolean) => {
    setTicked((current) => {
      const next = new Set(current);
      if (checked) {
        next.add(kind);
      } else {
        next.delete(kind);
      }
      return next;
    });
  };

  return (
    <div className="atlas-modal-backdrop">
      <form
        ref={formRef}
        tabIndex={-1}
        className="atlas-modal atlas-modal-compact atlas-integration-offer"
        role="dialog"
        aria-modal="true"
        aria-label="Resume agent sessions later"
        onSubmit={(event) => {
          event.preventDefault();
          void install();
        }}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            dismiss();
          } else if (event.key === "Enter" && !(event.target instanceof HTMLButtonElement)) {
            event.preventDefault();
            void install();
          }
        }}
      >
        <div className="atlas-modal-header">
          <span className="atlas-modal-title">Resume agent sessions later</span>
        </div>

        <p className="atlas-integration-offer-body">
          A small hook tells AtlasTerm each agent's session id, so a session can be reopened
          after you quit.
        </p>

        <div className="atlas-modal-fields">
          {rows.map((row) => (
            <div key={row.kind} className="atlas-integration-offer-row">
              <label className="atlas-checkbox-label">
                <input
                  type="checkbox"
                  checked={ticked.has(row.kind)}
                  disabled={installing}
                  onChange={(event) => toggle(row.kind, event.target.checked)}
                />
                {row.displayName}
              </label>
              {row.configPath ? (
                <span className="atlas-integration-offer-path">{row.configPath}</span>
              ) : null}
              {errors[row.kind] ? (
                <span className="atlas-integration-offer-error">{errors[row.kind]}</span>
              ) : null}
            </div>
          ))}
          {showPath ? (
            <div className="atlas-integration-offer-row">
              <label className="atlas-checkbox-label">
                <input
                  type="checkbox"
                  checked={addToPath}
                  disabled={installing}
                  onChange={(event) => setAddToPath(event.target.checked)}
                />
                Add atlas to your user PATH
              </label>
              {pathError ? (
                <span className="atlas-integration-offer-error">{pathError}</span>
              ) : null}
            </div>
          ) : null}
        </div>

        <div className="atlas-modal-footer">
          <button type="button" className="atlas-btn" onClick={dismiss} disabled={installing}>
            Not now
          </button>
          <button type="submit" className="atlas-btn atlas-btn-primary" disabled={installing}>
            Install
          </button>
        </div>
      </form>
    </div>
  );
}
