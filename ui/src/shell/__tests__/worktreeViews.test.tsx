/// <reference types="vite/client" />
/**
 * Spec 06 (Phase 6C, ui-views): New Worktree modal, Remove Worktree modal,
 * Sidebar section context menu, Inspector git status / bootstrap rows and
 * the App.tsx wiring (Requirements 25, 27-31).
 *
 * Vitest runs in the node environment with no DOM, so components render to
 * static HTML with `react-dom/server`. Effects never run, so the markup only
 * reflects the seeded store state; behaviour that needs effects (preview
 * fetch, status polling) is checked against the component sources.
 * Zustand's server snapshot is its initial state, so tests seed by mutating
 * `getInitialState()` before rendering.
 */
// Interaction tests (jsdom, @testing-library/react) live in worktreeViews.interaction.test.tsx.
import { createElement, type ComponentType } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  AgentManifest,
  BootstrapPreview,
  Session,
  SplitNode,
  Workspace,
  WorktreeBootstrapState,
} from "../../store/sessionTypes";

// TerminalManager / PtyClient pull in xterm addons that need browser globals.
vi.mock("../../terminal/TerminalManager", () => ({
  terminalManager: new Proxy({}, { get: () => () => undefined }),
}));
vi.mock("../../terminal/PtyClient", () => ({
  tauriPtyTransport: new Proxy({}, { get: () => () => Promise.resolve() }),
}));

const MAIN_ROOT = "C:\\src\\atlas repo";
const WT_ROOT = "C:\\Users\\User\\.atlasterm\\worktrees\\atlas repo\\agent-claude-20261216-0918";
const WT_BRANCH = "agent/claude-20261216-0918";

const BOOTSTRAP: WorktreeBootstrapState = {
  env: { ATLASTERM_WORKTREE: "1" },
  setup: "npm ci",
  copied: 2,
  linked: ["node_modules"],
  skipped: 0,
  configSource: `${MAIN_ROOT}\\.atlasterm.yaml`,
};

function paneNode(id: string, cwd: string): SplitNode {
  return {
    type: "pane",
    pane: {
      id,
      cwd,
      title: "pwsh",
      customTitle: null,
      shell: "pwsh.exe",
      shellArgs: [],
      shellLabel: "PowerShell 7",
      agent: null,
    },
  };
}

function section(
  id: string,
  name: string,
  root: string,
  extra: Partial<Workspace> = {},
): Workspace {
  return {
    id,
    name,
    root,
    repoRoot: null,
    isWorktree: false,
    branch: null,
    tabs: [
      {
        id: `${id}-tab`,
        title: null,
        layout: paneNode(`${id}-pane`, root),
        focusedPaneId: `${id}-pane`,
        zoomedPaneId: null,
        isGrid: false,
        gridShape: null,
        gridOrientation: "columns" as Workspace["tabs"][number]["gridOrientation"],
      },
    ],
    selectedTabId: `${id}-tab`,
    collapsedInSidebar: false,
    pinned: false,
    ...extra,
  };
}

const MAIN = section("sec-main", "atlas repo", MAIN_ROOT, {
  repoRoot: MAIN_ROOT,
  branch: "main",
});
const WORKTREE = section("sec-wt", WT_BRANCH, WT_ROOT, {
  // Same repo, different case/separators: must de-duplicate with MAIN.
  repoRoot: "c:/src/atlas repo",
  isWorktree: true,
  branch: WT_BRANCH,
  worktreeBootstrap: BOOTSTRAP,
});
const SCRATCH = section("sec-scratch", "scratchpad", "C:\\Users\\User\\scratch");

function makeSession(focused: string): Session {
  return {
    v: 2,
    // Worktree first so "prefer the non-worktree section" is exercised.
    workspaces: [WORKTREE, MAIN, SCRATCH],
    focusedWorkspaceId: focused,
    sidebarVisible: true,
    inspectorVisible: true,
    defaultFolder: "C:\\Users\\User",
  } as Session;
}

const MANIFESTS: AgentManifest[] = [
  { id: "zeta", displayName: "Zeta Agent", processNames: ["zeta"], launchCommand: ["zeta"] },
  { id: "codex", displayName: "Codex", processNames: ["codex"], launchCommand: ["codex"] },
  { id: "claude", displayName: "Claude Code", processNames: ["claude"], launchCommand: ["claude"] },
];

interface Seed {
  focused?: string;
  newWorktreeModal?: { repoSectionId?: string } | null;
  removeWorktreeSectionId?: string | null;
  sectionContextMenu?: { sectionId: string; x: number; y: number } | null;
}

function stubWindow(): void {
  const noop = () => {};
  vi.stubGlobal("window", {
    location: { search: "", href: "http://localhost/index.html" },
    matchMedia: () => ({ matches: true, addEventListener: noop, removeEventListener: noop }),
    addEventListener: noop,
    removeEventListener: noop,
    localStorage: { getItem: () => null, setItem: noop, removeItem: noop },
    requestAnimationFrame: () => 0,
    setInterval: () => 0,
    clearInterval: noop,
  });
}

async function seedStore(seed: Seed): Promise<void> {
  const { useSessionStore } = await import("../../store/sessionStore");
  const init = useSessionStore.getInitialState();
  Object.assign(init, {
    session: makeSession(seed.focused ?? MAIN.id),
    manifests: MANIFESTS,
    newWorktreeModal: seed.newWorktreeModal ?? null,
    removeWorktreeSectionId: seed.removeWorktreeSectionId ?? null,
    sectionContextMenu: seed.sectionContextMenu ?? null,
  });
}

type Loader = () => Promise<unknown>;

async function render(
  loader: Loader,
  name: string,
  seed: Seed = {},
  props: Record<string, unknown> = {},
): Promise<string> {
  stubWindow();
  await seedStore(seed);
  const mod = (await loader()) as Record<string, unknown>;
  const C = (mod[name] ?? mod.default) as ComponentType<Record<string, unknown>> | undefined;
  expect(typeof C, `${name} must be exported (named or default)`).toBe("function");
  return renderToStaticMarkup(createElement(C as ComponentType<Record<string, unknown>>, props));
}

const loadNewModal: Loader = () => import("../NewWorktreeModal");
const loadRemoveModal: Loader = () => import("../RemoveWorktreeModal");
const loadMenu: Loader = () => import("../SectionContextMenu");
const loadInspector: Loader = () => import("../Inspector");

const sources = import.meta.glob<string>(
  [
    "../NewWorktreeModal.tsx",
    "../RemoveWorktreeModal.tsx",
    "../SectionContextMenu.tsx",
    "../Sidebar.tsx",
    "../Inspector.tsx",
    "../../App.tsx",
    "../../styles/app.css",
  ],
  { query: "?raw", import: "default", eager: true },
);

function source(path: string): string {
  const src = sources[path];
  expect(src, `${path} must exist`).toBeTypeOf("string");
  return src ?? "";
}

function decode(s: string): string {
  return s
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#x27;|&#39;/g, "'");
}

/** Visible text with tags stripped and entities decoded. */
function text(html: string): string {
  return decode(html.replace(/<[^>]+>/g, " ")).replace(/\s+/g, " ");
}

/** Opening tag of the `<button>` whose text contains `label`. */
function buttonTag(html: string, label: string): string | null {
  const re = /<button\b[^>]*>(?:(?!<\/button>)[\s\S])*?<\/button>/g;
  for (const m of html.matchAll(re)) {
    if (text(m[0]).includes(label)) {
      return /^<button\b[^>]*>/.exec(m[0])?.[0] ?? null;
    }
  }
  return null;
}

/** Opening tag of the first `<input type="checkbox">` that follows `label`'s nearest preceding/enclosing `<label>`. */
function checkboxFor(html: string, label: string): string | null {
  const re = /<label\b[^>]*>(?:(?!<\/label>)[\s\S])*?<\/label>/g;
  for (const m of html.matchAll(re)) {
    if (text(m[0]).includes(label)) {
      const input = /<input\b[^>]*type="checkbox"[^>]*>/.exec(m[0]);
      if (input) return input[0];
    }
  }
  // Fallback: label text then a checkbox somewhere shortly after (e.g. htmlFor).
  const idx = html.indexOf(label.replace(/&/g, "&amp;"));
  if (idx === -1) return null;
  const before = html.slice(Math.max(0, idx - 600), idx);
  const after = html.slice(idx, idx + 600);
  const near =
    /<input\b[^>]*type="checkbox"[^>]*>(?![\s\S]*<input\b[^>]*type="checkbox")/.exec(before) ??
    /<input\b[^>]*type="checkbox"[^>]*>/.exec(after);
  return near?.[0] ?? null;
}

/** The `<select>` markup that follows a field label (inside the same `<label>` or right after it). */
function selectAfter(html: string, label: string): string | null {
  const idx = html.search(new RegExp(`>\\s*${label.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*<`));
  if (idx === -1) return null;
  const m = /<select\b[\s\S]*?<\/select>/.exec(html.slice(idx));
  return m?.[0] ?? null;
}

function isDisabled(tag: string | null): boolean {
  return tag !== null && /\sdisabled(=""|\s|>|\/)/.test(tag);
}

beforeEach(() => {
  vi.resetModules();
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("NewWorktreeModal (Requirement 27)", () => {
  it("renders nothing while closed", async () => {
    const html = await render(loadNewModal, "NewWorktreeModal", { newWorktreeModal: null });
    expect(html).toBe("");
  });

  it("renders a New Worktree dialog with the NewAgentModal classes", async () => {
    const html = await render(loadNewModal, "NewWorktreeModal", { newWorktreeModal: {} });
    expect(html).toContain("atlas-modal-backdrop");
    expect(html).toMatch(/class="[^"]*\batlas-modal\b/);
    expect(html).toMatch(/role="dialog"/);
    expect(text(html)).toContain("New Worktree");
    expect(html).toContain("atlas-field");
    expect(html).toContain("atlas-input");
    expect(html).toContain("atlas-btn");
  });

  it("has the Repository, Branch, Base branch, Launch agent, Shell and Bootstrap fields", async () => {
    const t = text(await render(loadNewModal, "NewWorktreeModal", { newWorktreeModal: {} }));
    for (const label of [
      "Repository",
      "Branch",
      "Base branch",
      "Launch agent",
      "Shell",
      "Bootstrap from .atlasterm.yaml",
    ]) {
      expect(t, label).toContain(label);
    }
  });

  it("lists one repository per repo root, skipping non-repo sections", async () => {
    const html = await render(loadNewModal, "NewWorktreeModal", { newWorktreeModal: {} });
    const select = selectAfter(html, "Repository");
    expect(select, "Repository <select>").not.toBeNull();
    const options = [...(select ?? "").matchAll(/<option\b[^>]*>[\s\S]*?<\/option>/g)].map((m) => m[0]);
    expect(options).toHaveLength(1);
    // Prefers the main checkout over the worktree section of the same repo.
    const opt = decode(options[0]);
    expect(opt.includes(MAIN.id) || opt.includes(MAIN.name) || opt.includes(MAIN_ROOT)).toBe(true);
    expect(opt).not.toContain(WORKTREE.id);
    expect(decode(select ?? "")).not.toContain("scratchpad");
  });

  it("offers None (plain shell) first, then manifests in NewAgentModal order", async () => {
    const html = await render(loadNewModal, "NewWorktreeModal", { newWorktreeModal: {} });
    const t = text(html);
    expect(t).toContain("None (plain shell)");
    const iNone = t.indexOf("None (plain shell)");
    const iClaude = t.indexOf("Claude Code", iNone);
    const iCodex = t.indexOf("Codex", iNone);
    const iZeta = t.indexOf("Zeta Agent", iNone);
    expect(iClaude).toBeGreaterThan(iNone);
    expect(iCodex).toBeGreaterThan(iClaude);
    expect(iZeta).toBeGreaterThan(iCodex);
  });

  it("offers the shell profiles in the Shell picker", async () => {
    const html = await render(loadNewModal, "NewWorktreeModal", { newWorktreeModal: {} });
    const select = selectAfter(html, "Shell");
    expect(select, "Shell <select>").not.toBeNull();
    expect(text(select ?? "")).toContain("PowerShell 7");
  });

  it("disables the Bootstrap checkbox until a config is found", async () => {
    const html = await render(loadNewModal, "NewWorktreeModal", { newWorktreeModal: {} });
    const box = checkboxFor(html, "Bootstrap from .atlasterm.yaml");
    expect(box, "bootstrap checkbox").not.toBeNull();
    expect(isDisabled(box)).toBe(true);
    expect(box).not.toMatch(/\schecked(=""|\s|>)/);
  });

  it("shows an enabled Create button, not Creating…", async () => {
    const html = await render(loadNewModal, "NewWorktreeModal", { newWorktreeModal: {} });
    const create = buttonTag(html, "Create");
    expect(create, "Create button").not.toBeNull();
    expect(text(html)).not.toContain("Creating…");
  });

  it("uses no emoji in its chrome", async () => {
    const html = await render(loadNewModal, "NewWorktreeModal", { newWorktreeModal: {} });
    expect(html).not.toMatch(/\p{Extended_Pictographic}/u);
  });

  it("wires the model helpers, preview, create and busy/error state", () => {
    const src = source("../NewWorktreeModal.tsx");
    expect(src).toMatch(/suggestBranchName/);
    expect(src).toMatch(/repoSectionsForPicker/);
    expect(src).toMatch(/worktreeBootstrapPreview/);
    expect(src).toMatch(/createWorktree|worktreeCreate/);
    expect(src).toContain("Creating…");
    expect(src).toContain("No .atlasterm.yaml or .aifactory/project.yaml worktree: section");
    // Preselects the context-menu repo section when given.
    expect(src).toMatch(/repoSectionId/);
    // Preview lists skips with their reasons.
    expect(src).toMatch(/skip/i);
    expect(src).toMatch(/reason/);
  });
});

describe("RemoveWorktreeModal (Requirement 29)", () => {
  it("renders nothing while closed", async () => {
    const html = await render(loadRemoveModal, "RemoveWorktreeModal", { removeWorktreeSectionId: null });
    expect(html).toBe("");
  });

  it("renders a Remove Worktree dialog for the section", async () => {
    const html = await render(loadRemoveModal, "RemoveWorktreeModal", {
      focused: WORKTREE.id,
      removeWorktreeSectionId: WORKTREE.id,
    });
    expect(html).toContain("atlas-modal-backdrop");
    expect(html).toMatch(/role="dialog"/);
    const t = text(html);
    expect(t).toContain("Remove Worktree");
    expect(t).toContain(WT_BRANCH);
    expect(buttonTag(html, "Remove"), "Remove button").not.toBeNull();
  });

  it("has an unchecked Force checkbox", async () => {
    const html = await render(loadRemoveModal, "RemoveWorktreeModal", {
      removeWorktreeSectionId: WORKTREE.id,
    });
    const box = checkboxFor(html, "Force (discard uncommitted changes)");
    expect(box, "force checkbox").not.toBeNull();
    expect(box).not.toMatch(/\schecked(=""|\s|>)/);
  });

  it("uses no emoji in its chrome", async () => {
    const html = await render(loadRemoveModal, "RemoveWorktreeModal", {
      removeWorktreeSectionId: WORKTREE.id,
    });
    expect(html).not.toMatch(/\p{Extended_Pictographic}/u);
  });

  it("loads status, gates Remove on dirty/force and keeps the modal open on dirty:", () => {
    const src = source("../RemoveWorktreeModal.tsx");
    expect(src).toMatch(/worktreeStatus/);
    expect(src).toMatch(/removeWorktree|worktreeRemove/);
    expect(src).toMatch(/dirtyCount/);
    expect(src).toMatch(/force/);
    expect(src).toMatch(/formatDirty|changed/);
    expect(src).toMatch(/ahead/);
    expect(src).toMatch(/disabled=/);
    expect(src).toMatch(/dirty:/);
  });
});

describe("SectionContextMenu (Requirement 28)", () => {
  it("renders nothing without a menu", async () => {
    const html = await render(loadMenu, "SectionContextMenu", { sectionContextMenu: null });
    expect(html).toBe("");
  });

  it("offers New, Remove and Reveal for a worktree section, at the click point", async () => {
    const html = await render(loadMenu, "SectionContextMenu", {
      sectionContextMenu: { sectionId: WORKTREE.id, x: 123, y: 45 },
    });
    expect(html).toMatch(/role="menu"/);
    expect(html).toMatch(/left:\s*123px/);
    expect(html).toMatch(/top:\s*45px/);
    const newItem = buttonTag(html, "New Worktree…");
    expect(newItem, "New Worktree… item").not.toBeNull();
    expect(isDisabled(newItem)).toBe(false);
    expect(buttonTag(html, "Remove Worktree…"), "Remove Worktree… item").not.toBeNull();
    expect(buttonTag(html, "Reveal in File Explorer"), "Reveal item").not.toBeNull();
  });

  it("hides Remove Worktree… for the main checkout", async () => {
    const html = await render(loadMenu, "SectionContextMenu", {
      sectionContextMenu: { sectionId: MAIN.id, x: 10, y: 10 },
    });
    expect(isDisabled(buttonTag(html, "New Worktree…"))).toBe(false);
    expect(text(html)).not.toContain("Remove Worktree");
    expect(buttonTag(html, "Reveal in File Explorer")).not.toBeNull();
  });

  it("disables New Worktree… for a section without a repo", async () => {
    const html = await render(loadMenu, "SectionContextMenu", {
      sectionContextMenu: { sectionId: SCRATCH.id, x: 10, y: 10 },
    });
    const newItem = buttonTag(html, "New Worktree…");
    expect(newItem, "New Worktree… item").not.toBeNull();
    expect(isDisabled(newItem)).toBe(true);
    expect(text(html)).not.toContain("Remove Worktree");
  });

  it("closes on outside mousedown / Escape and dispatches the store actions", () => {
    const src = source("../SectionContextMenu.tsx");
    expect(src).toMatch(/["']mousedown["']/);
    expect(src).toMatch(/["']Escape["']/);
    expect(src).toMatch(/openNewWorktreeModal/);
    expect(src).toMatch(/openRemoveWorktreeModal/);
    expect(src).toMatch(/worktreeReveal/);
    expect(src).toContain("atlas-context-menu");
  });
});

describe("Inspector git status and bootstrap rows (Requirement 30)", () => {
  it("shows the Bootstrap row, setup command and Re-run setup for a bootstrapped section", async () => {
    const html = await render(loadInspector, "Inspector", { focused: WORKTREE.id });
    const t = text(html);
    expect(t).toContain("Bootstrap");
    expect(t).toMatch(/2 copied\s*·\s*1 linked\s*·\s*0 skipped/);
    expect(t).toContain("npm ci");
    expect(buttonTag(html, "Re-run setup"), "Re-run setup button").not.toBeNull();
  });

  it("omits the Bootstrap row for a section without bootstrap state", async () => {
    const html = await render(loadInspector, "Inspector", { focused: MAIN.id });
    const t = text(html);
    // The SECTION block rendered for the focused section.
    expect(t).toContain("Default Folder");
    expect(t).toContain(MAIN_ROOT);
    expect(t).not.toContain("Re-run setup");
    expect(t).not.toMatch(/\d+ copied/);
  });

  it("reads worktree_status for the section root, polls every 10 s and on registryVersion", () => {
    const src = source("../Inspector.tsx");
    expect(src).toMatch(/worktreeStatus\(/);
    expect(src).toContain("Ahead / behind");
    expect(src).toContain("Dirty");
    expect(src).toContain("Git: Not a repository");
    expect(src).toMatch(/formatAheadBehind/);
    expect(src).toMatch(/formatDirty/);
    expect(src).toMatch(/10[_]?000/);
    expect(src).toMatch(/registryVersion/);
    expect(src).toMatch(/worktreeRerunSetup/);
  });
});

describe("App, Sidebar and styles wiring (Requirements 25, 28, 31)", () => {
  it("mounts the worktree modals and section menu", () => {
    const app = source("../../App.tsx");
    for (const name of ["NewWorktreeModal", "RemoveWorktreeModal", "SectionContextMenu"]) {
      expect(app, name).toMatch(new RegExp(`from\\s+["']\\./shell/${name}["']`));
      expect(app, name).toMatch(new RegExp(`<${name}\\b`));
    }
  });

  it("opens New Worktree on the newWorktree shortcut action", () => {
    const app = source("../../App.tsx");
    expect(app).toMatch(/case\s+["']newWorktree["']/);
    expect(app).toMatch(/openNewWorktreeModal\(/);
  });

  it("suppresses shortcuts while either worktree modal is open", () => {
    const app = source("../../App.tsx");
    expect(app).toMatch(/state\.newWorktreeModal\b/);
    expect(app).toMatch(/state\.removeWorktreeSectionId\b/);
  });

  it("opens the section context menu from a Sidebar section right-click", () => {
    const sidebar = source("../Sidebar.tsx");
    expect(sidebar).toMatch(/setSectionContextMenu/);
  });

  it("styles the worktree views in app.css", () => {
    const css = source("../../styles/app.css");
    expect(css).toMatch(/worktree/i);
  });
});

describe("New Worktree bootstrap flag (Requirement 16.2)", () => {
  const withConfig = {
    destination: WT_ROOT,
    config: { copy: [], link: [], setup: null, env: {} },
    plan: { actions: [], warnings: [] },
  } as unknown as BootstrapPreview;
  const noConfig = { ...withConfig, config: null } as BootstrapPreview;

  it("sends null while the preview is unknown so the backend default applies", async () => {
    const { bootstrapRequestFlag } = await import("../worktreeModel");
    expect(bootstrapRequestFlag(null, false)).toBeNull();
    expect(bootstrapRequestFlag(null, true)).toBeNull();
  });

  it("follows the checkbox when a config exists and is false without one", async () => {
    const { bootstrapRequestFlag } = await import("../worktreeModel");
    expect(bootstrapRequestFlag(withConfig, true)).toBe(true);
    expect(bootstrapRequestFlag(withConfig, false)).toBe(false);
    expect(bootstrapRequestFlag(noConfig, true)).toBe(false);
  });

  it("passes the helper result to createWorktree", () => {
    const src = source("../NewWorktreeModal.tsx");
    expect(src).toMatch(/bootstrap:\s*bootstrapRequestFlag\(preview, bootstrap\)/);
    expect(src).not.toMatch(/bootstrap:\s*hasConfig \? bootstrap : false/);
  });
});
