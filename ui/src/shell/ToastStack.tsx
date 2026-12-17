import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import { useSessionStore } from "../store/sessionStore";
import { isTauriRuntime } from "../terminal/PtyClient";
import {
  TOAST_TTL_MS,
  dismissToast,
  pushToast,
  showsSourceBadge,
  type ToastItem,
} from "./toastQueue";

/** Stackable in-app toasts fed by Rust's `notification-toast` event (main window only). */
export function ToastStack() {
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const timers = useRef(new Map<string, ReturnType<typeof setTimeout>>());

  const dismiss = (id: string) => {
    const timer = timers.current.get(id);
    if (timer !== undefined) {
      clearTimeout(timer);
      timers.current.delete(id);
    }
    setToasts((list) => dismissToast(list, id));
  };

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const pending = timers.current;
    const unlisten = listen<ToastItem>("notification-toast", (event) => {
      const item = event.payload;
      const previous = pending.get(item.id);
      if (previous !== undefined) clearTimeout(previous);
      pending.set(
        item.id,
        setTimeout(() => {
          pending.delete(item.id);
          setToasts((list) => dismissToast(list, item.id));
        }, TOAST_TTL_MS),
      );
      setToasts((list) => pushToast(list, item));
    });
    return () => {
      void unlisten.then((fn) => fn());
      for (const timer of pending.values()) clearTimeout(timer);
      pending.clear();
    };
  }, []);

  if (toasts.length === 0) {
    return null;
  }

  return (
    <div className="atlas-toast-stack" role="status" aria-live="polite">
      {toasts.map((toast) => (
        <div
          key={toast.id}
          className={`atlas-toast${toast.paneId ? " is-actionable" : ""}`}
          onClick={() => {
            if (toast.paneId) {
              void useSessionStore.getState().focusPane(toast.paneId);
            }
            dismiss(toast.id);
          }}
        >
          <div className="atlas-toast-text">
            <div className="atlas-toast-title">
              <span className="atlas-toast-title-text">{toast.title}</span>
              {showsSourceBadge(toast) ? (
                <span className="atlas-toast-badge">{toast.source}</span>
              ) : null}
            </div>
            {toast.body ? <div className="atlas-toast-body">{toast.body}</div> : null}
          </div>
          <button
            type="button"
            className="atlas-toast-close"
            aria-label="Dismiss notification"
            onClick={(e) => {
              e.stopPropagation();
              dismiss(toast.id);
            }}
          >
            ×
          </button>
        </div>
      ))}
    </div>
  );
}
