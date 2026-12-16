import { describe, expect, it } from "vitest";
import type { AgentManifest } from "../store/sessionTypes";
import type { IntegrationStatus } from "../store/integrationTypes";
import { initialTicked, kindsToInstall, offerRows } from "./integrationOffer";

// Spec E.21: pure helpers behind the first-launch Integration Offer modal.
// `initialTicked` may return a Set or an array of kinds; both are normalized here, and the
// `ticked` argument of `kindsToInstall` is always produced by `initialTicked` itself so the
// test does not depend on the container type the implementation chose.

function status(kind: string, over: Record<string, unknown> = {}): IntegrationStatus {
  return {
    kind,
    mechanism: "hook",
    installed: false,
    version: null,
    configPath: `C:\\Users\\dev\\.${kind}\\settings.json`,
    cliPath: `C:\\Users\\dev\\AppData\\Roaming\\npm\\${kind}.cmd`,
    note: null,
    ...over,
  } as unknown as IntegrationStatus;
}

function manifest(id: string, displayName: string): AgentManifest {
  return {
    id,
    displayName,
    version: 1,
    processNames: [id],
    launchCommand: [id],
    resumeCommand: null,
  };
}

function kinds(value: unknown): string[] {
  if (value instanceof Set) return Array.from(value as Set<string>);
  if (Array.isArray(value)) return value as string[];
  throw new Error(`unexpected ticked container: ${String(value)}`);
}

function rowValues(row: unknown): unknown[] {
  return Object.values(row as Record<string, unknown>);
}

const manifests: AgentManifest[] = [
  manifest("claude", "Claude Code"),
  manifest("codex", "Codex"),
  manifest("copilot", "GitHub Copilot"),
];

describe("integrationOffer.initialTicked", () => {
  it("ticks every offered kind with a cliPath", () => {
    const offer = [status("claude"), status("codex")];
    expect(kinds(initialTicked(offer)).sort()).toEqual(["claude", "codex"]);
  });

  it("leaves kinds without a cliPath unticked", () => {
    const offer = [
      status("claude"),
      status("codex", { cliPath: null }),
      status("copilot", { cliPath: undefined }),
    ];
    expect(kinds(initialTicked(offer))).toEqual(["claude"]);
  });

  it("is empty for an empty offer", () => {
    expect(kinds(initialTicked([]))).toEqual([]);
  });
});

describe("integrationOffer.offerRows", () => {
  it("uses the manifest displayName for each row, in offer order", () => {
    const offer = [status("codex"), status("claude")];
    const rows = offerRows(offer, manifests);
    expect(rows).toHaveLength(2);
    expect(rowValues(rows[0])).toContain("Codex");
    expect(rowValues(rows[0])).toContain("codex");
    expect(rowValues(rows[1])).toContain("Claude Code");
    expect(rowValues(rows[1])).toContain("claude");
  });

  it("falls back to the kind when no manifest matches", () => {
    const offer = [status("antigravity")];
    const rows = offerRows(offer, manifests);
    expect(rows).toHaveLength(1);
    const values = rowValues(rows[0]);
    expect(values).toContain("antigravity");
    expect(values).not.toContain("Claude Code");
    expect(values).not.toContain("Codex");
  });

  it("falls back to the kind when the manifest displayName is empty", () => {
    const offer = [status("codex")];
    const rows = offerRows(offer, [manifest("codex", "")]);
    expect(rowValues(rows[0])).toContain("codex");
  });

  it("exposes the config path so the row can show it", () => {
    const path = "C:\\Users\\dev\\.claude\\settings.json";
    const rows = offerRows([status("claude", { configPath: path })], manifests);
    const flat = JSON.stringify(rows[0]);
    expect(flat).toContain(JSON.stringify(path).slice(1, -1));
  });
});

describe("integrationOffer.kindsToInstall", () => {
  it("returns ticked kinds in offer order, not tick order", () => {
    const offer = [status("claude"), status("codex"), status("copilot")];
    const tickedReversed = initialTicked([status("copilot"), status("claude"), status("codex")]);
    expect(kindsToInstall(offer, tickedReversed)).toEqual(["claude", "codex", "copilot"]);
  });

  it("drops unticked kinds", () => {
    const offer = [status("claude"), status("codex"), status("copilot")];
    const ticked = initialTicked([status("copilot"), status("claude")]);
    expect(kindsToInstall(offer, ticked)).toEqual(["claude", "copilot"]);
  });

  it("ignores ticked kinds that are not in the offer", () => {
    const offer = [status("codex")];
    const ticked = initialTicked([status("claude"), status("codex")]);
    expect(kindsToInstall(offer, ticked)).toEqual(["codex"]);
  });

  it("is empty when nothing is ticked", () => {
    const offer = [status("claude"), status("codex")];
    expect(kindsToInstall(offer, initialTicked([]))).toEqual([]);
  });

  it("installs the default ticks of a mixed offer in offer order", () => {
    const offer = [status("copilot"), status("codex", { cliPath: null }), status("claude")];
    expect(kindsToInstall(offer, initialTicked(offer))).toEqual(["copilot", "claude"]);
  });
});
