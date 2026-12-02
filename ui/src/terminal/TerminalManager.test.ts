import { describe, expect, it } from "vitest";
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
