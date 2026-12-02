export const MAX_WEBGL_CONTEXTS = 6;

/**
 * Pure LRU tracker for bounding active WebGL contexts across many open panes.
 * Panes evicted from the pool fall back to xterm.js's default Canvas renderer.
 */
export class WebglContextPool {
  private readonly maxActive: number;
  private readonly order: string[] = [];

  constructor(maxActive = MAX_WEBGL_CONTEXTS) {
    this.maxActive = Math.max(1, maxActive);
  }

  touch(paneId: string): string | null {
    const existing = this.order.indexOf(paneId);
    if (existing !== -1) {
      this.order.splice(existing, 1);
      this.order.push(paneId);
      return null;
    }
    this.order.push(paneId);
    if (this.order.length > this.maxActive) {
      return this.order.shift() ?? null;
    }
    return null;
  }

  remove(paneId: string): void {
    const idx = this.order.indexOf(paneId);
    if (idx !== -1) {
      this.order.splice(idx, 1);
    }
  }

  activeIds(): readonly string[] {
    return this.order;
  }
}
