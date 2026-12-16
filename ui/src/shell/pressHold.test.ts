import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createPressHold } from "./pressHold";

describe("createPressHold", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  const make = () => {
    const onShowProgress = vi.fn();
    const onFire = vi.fn();
    const onCancel = vi.fn();
    const h = createPressHold({ onShowProgress, onFire, onCancel });
    return { h, onShowProgress, onFire, onCancel };
  };

  it("shows nothing before 150 ms, progress at 150 ms, fires at 3000 ms", () => {
    const { h, onShowProgress, onFire } = make();
    h.down(0, 0);
    vi.advanceTimersByTime(149);
    expect(onShowProgress).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(onShowProgress).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(2849);
    expect(onFire).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(onFire).toHaveBeenCalledTimes(1);
  });

  it("up() at 2999 ms cancels without firing", () => {
    const { h, onFire, onCancel } = make();
    h.down(0, 0);
    vi.advanceTimersByTime(2999);
    h.up();
    vi.advanceTimersByTime(5000);
    expect(onFire).not.toHaveBeenCalled();
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(h.consumeClick()).toBe(false);
  });

  it("5 px move cancels, 3 px move does not", () => {
    const a = make();
    a.h.down(10, 10);
    a.h.move(13, 10);
    vi.advanceTimersByTime(3000);
    expect(a.onFire).toHaveBeenCalledTimes(1);

    const b = make();
    b.h.down(10, 10);
    b.h.move(15, 10);
    vi.advanceTimersByTime(3000);
    expect(b.onFire).not.toHaveBeenCalled();
  });

  it("cancel() cancels", () => {
    const { h, onFire } = make();
    h.down(0, 0);
    vi.advanceTimersByTime(500);
    h.cancel();
    vi.advanceTimersByTime(5000);
    expect(onFire).not.toHaveBeenCalled();
  });

  it("consumeClick is true once after a fire", () => {
    const { h } = make();
    h.down(0, 0);
    vi.advanceTimersByTime(3000);
    expect(h.consumeClick()).toBe(true);
    expect(h.consumeClick()).toBe(false);
  });
});
