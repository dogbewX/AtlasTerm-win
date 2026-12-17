/**
 * Pure in-app toast queue logic (no React, no Tauri) for `ToastStack`.
 *
 * `ToastItem` mirrors the Rust `ToastPayload` emitted as the `notification-toast` event
 * (crates/atlasterm-app/src/notifications.rs).
 */

export type ToastSound = "none" | "done" | "request";

export interface ToastItem {
  id: string;
  title: string;
  body?: string | null;
  sound: ToastSound;
  paneId?: string | null;
  source: string;
  createdAtMs: number;
}

export const MAX_TOASTS = 3;
export const TOAST_TTL_MS = 5000;

/** Appends `item`, dropping the oldest toasts beyond `MAX_TOASTS`. */
export function pushToast(list: readonly ToastItem[], item: ToastItem): ToastItem[] {
  const next = [...list.filter((t) => t.id !== item.id), item];
  return next.length > MAX_TOASTS ? next.slice(next.length - MAX_TOASTS) : next;
}

export function dismissToast(list: readonly ToastItem[], id: string): ToastItem[] {
  return list.filter((t) => t.id !== id);
}

/** Ids of toasts that have been shown for at least `TOAST_TTL_MS` at `nowMs`. */
export function expiredToastIds(list: readonly ToastItem[], nowMs: number): string[] {
  return list.filter((t) => nowMs - t.createdAtMs >= TOAST_TTL_MS).map((t) => t.id);
}

/** Agent-attention toasts carry no badge; `cli`, `settings` and other sources are labelled. */
export function showsSourceBadge(item: Pick<ToastItem, "source">): boolean {
  return item.source !== "agent";
}
