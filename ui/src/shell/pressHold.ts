// Pure press-and-hold tracker (no React/DOM). Used by sidebar rows to start
// inline rename after a 3 s hold.

export interface PressHoldOptions {
  holdMs?: number;
  showDelayMs?: number;
  moveTolerancePx?: number;
  onShowProgress?: () => void;
  onFire: () => void;
  onCancel?: () => void;
  setTimer?: (fn: () => void, ms: number) => unknown;
  clearTimer?: (handle: unknown) => void;
}

export interface PressHold {
  down(x: number, y: number): void;
  move(x: number, y: number): void;
  up(): void;
  cancel(): void;
  /** True exactly once after a fire; swallows the click that follows release. */
  consumeClick(): boolean;
}

export function createPressHold(opts: PressHoldOptions): PressHold {
  const holdMs = opts.holdMs ?? 3000;
  const showDelayMs = opts.showDelayMs ?? 150;
  const tolerance = opts.moveTolerancePx ?? 4;
  const setTimer = opts.setTimer ?? ((fn, ms) => setTimeout(fn, ms));
  const clearTimer =
    opts.clearTimer ?? ((h) => clearTimeout(h as ReturnType<typeof setTimeout>));

  let showTimer: unknown = null;
  let fireTimer: unknown = null;
  let active = false;
  let progressShown = false;
  let fired = false;
  let originX = 0;
  let originY = 0;

  const stopTimers = () => {
    if (showTimer !== null) clearTimer(showTimer);
    if (fireTimer !== null) clearTimer(fireTimer);
    showTimer = null;
    fireTimer = null;
  };

  const cancel = () => {
    if (!active) return;
    active = false;
    stopTimers();
    if (progressShown) {
      progressShown = false;
      opts.onCancel?.();
    }
  };

  return {
    down(x, y) {
      cancel();
      fired = false;
      active = true;
      progressShown = false;
      originX = x;
      originY = y;
      showTimer = setTimer(() => {
        showTimer = null;
        progressShown = true;
        opts.onShowProgress?.();
      }, showDelayMs);
      fireTimer = setTimer(() => {
        fireTimer = null;
        active = false;
        progressShown = false;
        fired = true;
        stopTimers();
        opts.onFire();
      }, holdMs);
    },
    move(x, y) {
      if (!active) return;
      if (Math.hypot(x - originX, y - originY) > tolerance) cancel();
    },
    up: cancel,
    cancel,
    consumeClick() {
      const was = fired;
      fired = false;
      return was;
    },
  };
}
