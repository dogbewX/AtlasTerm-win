import { describe, expect, it } from "vitest";
import { formatElapsed, rollUpAgentStates } from "./sessionTypes";

describe("Agent UI rollup & elapsed formatting", () => {
  it("rolls up agent states worst-first (blocked > done > working > idle)", () => {
    expect(rollUpAgentStates([])).toBeNull();
    expect(rollUpAgentStates(["idle", "working"])).toBe("working");
    expect(rollUpAgentStates(["working", "done", "idle"])).toBe("done");
    expect(rollUpAgentStates(["done", "blocked", "working"])).toBe("blocked");
  });

  it("formats elapsed durations matching AtlasKit ElapsedFormat", () => {
    const base = 1_000_000_000;
    expect(formatElapsed(base, base + 42_000)).toBe("42s");
    expect(formatElapsed(base, base + 65_000)).toBe("1:05");
    expect(formatElapsed(base, base + 3_900_000)).toBe("1h 05m");
    expect(formatElapsed(base, base + 18 * 3_600_000)).toBe("18h");
    expect(formatElapsed(base, base + (2 * 24 + 3) * 3_600_000)).toBe("2d 03h");
  });
});
