import { describe, expect, it } from "vitest";

// Spec 05 D.18/D.19 and acceptance criterion 2: source-level checks of the ToastStack
// component, its App.tsx wiring and its stylesheet. Vitest runs in node with no DOM and
// this project has no @types/node, so sources are read raw via Vite (missing files are
// absent keys).
const sources = import.meta.glob<string>(
  ["../App.tsx", "./ToastStack.tsx", "../styles/app.css"],
  { query: "?raw", import: "default", eager: true },
);

const app = sources["../App.tsx"] ?? "";
const stack = sources["./ToastStack.tsx"];
const css = sources["../styles/app.css"] ?? "";

function cssRule(selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = new RegExp(`${escaped}\\s*\\{([^}]*)\\}`).exec(css);
  return match?.[1] ?? "";
}

describe("App.tsx (criterion 2)", () => {
  it("no longer writes document.title (Rust owns the window title)", () => {
    expect(app).not.toMatch(/document\.title/);
  });

  it("renders <ToastStack /> imported from ./shell/ToastStack", () => {
    expect(app).toMatch(/ToastStack/);
    expect(app).toMatch(/from\s+["']\.\/shell\/ToastStack["']/);
    expect(app).toMatch(/<ToastStack\b/);
  });

  it("listens for tray-action and opens the New Agent modal on newAgent", () => {
    expect(app).toMatch(/tray-action/);
    expect(app).toMatch(/["']newAgent["']/);
    expect(app).toMatch(/["']openSettings["']/);
    expect(app).toMatch(/setNewAgentModalOpen\(\s*true\s*\)/);
  });
});

describe("ToastStack.tsx", () => {
  it("exists", () => {
    expect(stack, "ui/src/shell/ToastStack.tsx must exist").toBeTypeOf("string");
  });

  it("subscribes to notification-toast only in the Tauri runtime", () => {
    const src = stack ?? "";
    expect(src).toMatch(/listen\s*(<[^>]*>)?\s*\(\s*["']notification-toast["']/);
    expect(src).toMatch(/isTauriRuntime\s*\(/);
    expect(src).toMatch(/useEffect/);
  });

  it("uses the pure toast queue helpers", () => {
    const src = stack ?? "";
    expect(src).toMatch(/from\s+["']\.\/toastQueue["']/);
    expect(src).toMatch(/pushToast/);
    expect(src).toMatch(/dismissToast/);
    expect(src).toMatch(/showsSourceBadge/);
  });

  it("focuses the toast's pane through the session store on click", () => {
    const src = stack ?? "";
    expect(src).toMatch(/useSessionStore\.getState\(\)\.focusPane\(/);
  });

  it("renders the .atlas-toast-stack container and a dismiss button", () => {
    const src = stack ?? "";
    expect(src).toMatch(/atlas-toast-stack/);
    expect(src).toMatch(/×|&times;|\\u00d7/i);
  });
});

describe("app.css .atlas-toast-stack", () => {
  const rule = cssRule(".atlas-toast-stack");

  it("is defined", () => {
    expect(rule.trim().length, ".atlas-toast-stack rule must exist in app.css").toBeGreaterThan(0);
  });

  it("is fixed bottom-right above the 22 px status bar", () => {
    expect(rule).toMatch(/position\s*:\s*fixed/);
    expect(rule).toMatch(/right\s*:\s*12px/);
    expect(rule).toMatch(/bottom\s*:\s*30px/);
  });

  it("sits below modals (z-index 90 < 100)", () => {
    expect(rule).toMatch(/z-index\s*:\s*90\b/);
  });
});
