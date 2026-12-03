import { describe, expect, it, vi } from "vitest";
import {
  countPasteLines,
  flattenPasteToOneLine,
  isMultilinePaste,
} from "./PasteEncoder";
import {
  AckCoalescer,
  decodePtyFrame,
  FRAME_ERROR,
  FRAME_EXITED,
  FRAME_OUTPUT,
  FRAME_TITLE,
} from "./PtyProtocol";
import {
  ATLAS_DARK_THEME,
  ATLAS_LIGHT_THEME,
  resolveTerminalTheme,
} from "./TerminalThemes";
import { WebglContextPool } from "./WebglContextPool";

describe("WebglContextPool", () => {
  it("evicts the least-recently-used pane when exceeding capacity", () => {
    const pool = new WebglContextPool(2);
    expect(pool.touch("p1")).toBeNull();
    expect(pool.touch("p2")).toBeNull();
    // Touch p1 so p2 becomes least-recently-used
    expect(pool.touch("p1")).toBeNull();
    expect(pool.touch("p3")).toBe("p2");
    expect(pool.activeIds()).toEqual(["p1", "p3"]);
  });

  it("removes disposed panes cleanly", () => {
    const pool = new WebglContextPool(3);
    pool.touch("p1");
    pool.touch("p2");
    pool.remove("p1");
    expect(pool.activeIds()).toEqual(["p2"]);
  });
});

describe("PtyProtocol", () => {
  it("decodes output frames with sequence number and raw payload", () => {
    const payload = new TextEncoder().encode("PS C:\\>");
    const frame = new Uint8Array(5 + payload.length);
    frame[0] = FRAME_OUTPUT;
    new DataView(frame.buffer).setUint32(1, 7, false);
    frame.set(payload, 5);

    const decoded = decodePtyFrame(frame.buffer);
    expect(decoded).not.toBeNull();
    expect(decoded?.kind).toBe("output");
    if (decoded?.kind === "output") {
      expect(decoded.seq).toBe(7);
      expect(new TextDecoder().decode(decoded.payload)).toBe("PS C:\\>");
    }
  });

  it("decodes exited frames including negative signed exit codes", () => {
    const frame = new Uint8Array(5);
    frame[0] = FRAME_EXITED;
    new DataView(frame.buffer).setInt32(1, -1, false);

    expect(decodePtyFrame(frame)).toEqual({ kind: "exited", exitCode: -1 });
  });

  it("decodes title and error frames", () => {
    const titleBytes = new TextEncoder().encode("Windows PowerShell");
    const titleFrame = new Uint8Array([FRAME_TITLE, ...titleBytes]);
    expect(decodePtyFrame(titleFrame)).toEqual({
      kind: "title",
      title: "Windows PowerShell",
    });

    const errBytes = new TextEncoder().encode("spawn failed");
    const errFrame = new Uint8Array([FRAME_ERROR, ...errBytes]);
    expect(decodePtyFrame(errFrame)).toEqual({
      kind: "error",
      message: "spawn failed",
    });
  });

  it("rejects empty, truncated, or unknown frames", () => {
    expect(decodePtyFrame(new Uint8Array(0))).toBeNull();
    expect(decodePtyFrame(new Uint8Array([FRAME_OUTPUT, 0, 1]))).toBeNull();
    expect(decodePtyFrame(new Uint8Array([FRAME_EXITED, 0]))).toBeNull();
    expect(decodePtyFrame(new Uint8Array([0xff, 1, 2]))).toBeNull();
  });
});

describe("AckCoalescer", () => {
  it("flushes immediately when reaching threshold and on timer for small bursts", () => {
    vi.useFakeTimers();
    try {
      const flushed: number[] = [];
      const coalescer = new AckCoalescer((n) => flushed.push(n), 100, 16);

      coalescer.record(40);
      coalescer.record(30);
      expect(flushed).toEqual([]);

      // Crossing threshold flushes immediately
      coalescer.record(50);
      expect(flushed).toEqual([120]);

      // Small remainder flushes after timer
      coalescer.record(25);
      vi.advanceTimersByTime(16);
      expect(flushed).toEqual([120, 25]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("TerminalThemes", () => {
  it("resolves Atlas Dark and Atlas Light themes with full 16 ANSI colors", () => {
    expect(resolveTerminalTheme("dark")).toEqual(ATLAS_DARK_THEME);
    expect(resolveTerminalTheme("light")).toEqual(ATLAS_LIGHT_THEME);
    expect(ATLAS_DARK_THEME.background).toBe("#0D1117");
    expect(ATLAS_LIGHT_THEME.background).toBe("#FFFFFF");
    expect(ATLAS_DARK_THEME.brightWhite).toBe("#F0F6FC");
    expect(ATLAS_LIGHT_THEME.brightWhite).toBe("#8C959F");
  });
});

describe("PasteEncoder", () => {
  it("detects multiline pastes, counts lines, and flattens to one line", () => {
    expect(isMultilinePaste("echo hello")).toBe(false);
    expect(isMultilinePaste("line1\r\nline2\r\nline3")).toBe(true);
    expect(countPasteLines("line1\r\nline2\r\nline3\r\n")).toBe(3);
    expect(flattenPasteToOneLine("  git status\r\n  git diff \n")).toBe(
      "git status git diff",
    );
  });
});
