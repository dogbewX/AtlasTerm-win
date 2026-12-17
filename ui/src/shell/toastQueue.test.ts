import { describe, expect, it } from "vitest";
import {
  MAX_TOASTS,
  TOAST_TTL_MS,
  dismissToast,
  expiredToastIds,
  pushToast,
  showsSourceBadge,
  type ToastItem,
} from "./toastQueue";

// Spec 05 D.17: pure toast queue behind the in-app ToastStack. `ToastItem` mirrors the
// Rust `ToastPayload` emitted on "notification-toast" (camelCase fields).

const BASE_MS = 1_700_000_000_000;

function toast(id: string, over: Partial<ToastItem> = {}): ToastItem {
  return {
    id,
    title: `Claude Code needs you`,
    body: "Main · waiting for approval",
    sound: "request",
    paneId: `pane-${id}`,
    source: "agent",
    createdAtMs: BASE_MS,
    ...over,
  };
}

function ids(list: readonly ToastItem[]): string[] {
  return list.map((t) => t.id);
}

describe("constants", () => {
  it("caps the stack at 3 toasts with a 5 s TTL", () => {
    expect(MAX_TOASTS).toBe(3);
    expect(TOAST_TTL_MS).toBe(5000);
  });
});

describe("pushToast", () => {
  it("appends to an empty list", () => {
    const out = pushToast([], toast("a"));
    expect(ids(out)).toEqual(["a"]);
  });

  it("appends in arrival order up to the cap", () => {
    let list: ToastItem[] = [];
    list = pushToast(list, toast("a"));
    list = pushToast(list, toast("b"));
    list = pushToast(list, toast("c"));
    expect(ids(list)).toEqual(["a", "b", "c"]);
  });

  it("drops the oldest toast when a 4th arrives", () => {
    let list: ToastItem[] = [];
    for (const id of ["a", "b", "c", "d"]) list = pushToast(list, toast(id));
    expect(list).toHaveLength(3);
    expect(ids(list)).toEqual(["b", "c", "d"]);
  });

  it("keeps only the newest 3 after many pushes", () => {
    let list: ToastItem[] = [];
    for (const id of ["a", "b", "c", "d", "e", "f"]) list = pushToast(list, toast(id));
    expect(ids(list)).toEqual(["d", "e", "f"]);
  });

  it("trims an over-long input list down to the cap", () => {
    const list = [toast("a"), toast("b"), toast("c"), toast("d")];
    expect(ids(pushToast(list, toast("e")))).toEqual(["c", "d", "e"]);
  });

  it("does not mutate the input list", () => {
    const list = [toast("a"), toast("b"), toast("c")];
    const snapshot = ids(list);
    const out = pushToast(list, toast("d"));
    expect(ids(list)).toEqual(snapshot);
    expect(out).not.toBe(list);
  });

  it("preserves the pushed item's fields", () => {
    const item = toast("x", { title: "Build done", source: "cli", sound: "none" });
    const out = pushToast([], item);
    expect(out[0]).toEqual(item);
  });
});

describe("dismissToast", () => {
  it("removes the toast with the given id", () => {
    const list = [toast("a"), toast("b"), toast("c")];
    expect(ids(dismissToast(list, "b"))).toEqual(["a", "c"]);
  });

  it("returns an equivalent list for an unknown id", () => {
    const list = [toast("a"), toast("b")];
    expect(ids(dismissToast(list, "zzz"))).toEqual(["a", "b"]);
  });

  it("handles an empty list", () => {
    expect(dismissToast([], "a")).toEqual([]);
  });

  it("does not mutate the input list", () => {
    const list = [toast("a"), toast("b")];
    dismissToast(list, "a");
    expect(ids(list)).toEqual(["a", "b"]);
  });
});

describe("expiredToastIds", () => {
  it("is empty for an empty list", () => {
    expect(expiredToastIds([], BASE_MS + 10_000)).toEqual([]);
  });

  it("does not expire a toast before 5000 ms", () => {
    const list = [toast("a", { createdAtMs: BASE_MS })];
    expect(expiredToastIds(list, BASE_MS)).toEqual([]);
    expect(expiredToastIds(list, BASE_MS + 4999)).toEqual([]);
  });

  it("expires a toast at exactly 5000 ms", () => {
    const list = [toast("a", { createdAtMs: BASE_MS })];
    expect(expiredToastIds(list, BASE_MS + 5000)).toEqual(["a"]);
  });

  it("expires a toast after 5000 ms", () => {
    const list = [toast("a", { createdAtMs: BASE_MS })];
    expect(expiredToastIds(list, BASE_MS + 60_000)).toEqual(["a"]);
  });

  it("returns only the toasts whose TTL has elapsed", () => {
    const list = [
      toast("old", { createdAtMs: BASE_MS }),
      toast("edge", { createdAtMs: BASE_MS + 1000 }),
      toast("new", { createdAtMs: BASE_MS + 4000 }),
    ];
    const out = expiredToastIds(list, BASE_MS + 6000);
    expect([...out].sort()).toEqual(["edge", "old"]);
  });
});

describe("showsSourceBadge", () => {
  it("is false for agent toasts", () => {
    expect(showsSourceBadge(toast("a", { source: "agent" }))).toBe(false);
  });

  it("is true for cli toasts", () => {
    expect(showsSourceBadge(toast("a", { source: "cli" }))).toBe(true);
  });

  it("is true for settings and any other non-agent source", () => {
    expect(showsSourceBadge(toast("a", { source: "settings" }))).toBe(true);
    expect(showsSourceBadge(toast("a", { source: "hook" }))).toBe(true);
  });
});
