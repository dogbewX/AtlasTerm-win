export const FRAME_OUTPUT = 0x01;
export const FRAME_EXITED = 0x02;
export const FRAME_ERROR = 0x03;
export const FRAME_TITLE = 0x04;

export const ACK_FLUSH_THRESHOLD_BYTES = 32 * 1024;
export const ACK_FLUSH_DELAY_MS = 16;

export type PtyFrame =
  | { kind: "output"; seq: number; payload: Uint8Array }
  | { kind: "exited"; exitCode: number }
  | { kind: "error"; message: string }
  | { kind: "title"; title: string };

const utf8Decoder = new TextDecoder();

/**
 * Normalizes a Tauri binary channel payload into a Uint8Array.
 */
export function toUint8Array(raw: ArrayBuffer | Uint8Array | number[]): Uint8Array {
  if (raw instanceof Uint8Array) {
    return raw;
  }
  if (raw instanceof ArrayBuffer) {
    return new Uint8Array(raw);
  }
  return new Uint8Array(raw);
}

/**
 * Decodes a binary PTY frame produced by crates/atlasterm-app/src/pty_protocol.rs.
 */
export function decodePtyFrame(
  raw: ArrayBuffer | Uint8Array | number[],
): PtyFrame | null {
  const bytes = toUint8Array(raw);
  if (bytes.byteLength === 0) {
    return null;
  }

  const tag = bytes[0];
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);

  switch (tag) {
    case FRAME_OUTPUT: {
      if (bytes.byteLength < 5) {
        return null;
      }
      const seq = view.getUint32(1, false);
      const payload = bytes.subarray(5);
      return { kind: "output", seq, payload };
    }
    case FRAME_EXITED: {
      if (bytes.byteLength < 5) {
        return null;
      }
      const exitCode = view.getInt32(1, false);
      return { kind: "exited", exitCode };
    }
    case FRAME_ERROR: {
      const message = utf8Decoder.decode(bytes.subarray(1));
      return { kind: "error", message };
    }
    case FRAME_TITLE: {
      const title = utf8Decoder.decode(bytes.subarray(1));
      return { kind: "title", title };
    }
    default:
      return null;
  }
}

/**
 * Coalesces per-chunk xterm.js write completion ACKs to keep IPC overhead low while
 * keeping Rust's 512 KB in-flight byte budget continuously replenished.
 */
export class AckCoalescer {
  private pendingBytes = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private readonly thresholdBytes: number;
  private readonly delayMs: number;
  private readonly onFlush: (bytes: number) => void;

  constructor(
    onFlush: (bytes: number) => void,
    thresholdBytes = ACK_FLUSH_THRESHOLD_BYTES,
    delayMs = ACK_FLUSH_DELAY_MS,
  ) {
    this.onFlush = onFlush;
    this.thresholdBytes = Math.max(1, thresholdBytes);
    this.delayMs = Math.max(1, delayMs);
  }

  record(bytes: number): void {
    if (bytes <= 0) {
      return;
    }
    this.pendingBytes += bytes;
    if (this.pendingBytes >= this.thresholdBytes) {
      this.flush();
      return;
    }
    if (this.timer === null) {
      this.timer = setTimeout(() => {
        this.timer = null;
        this.flush();
      }, this.delayMs);
    }
  }

  flush(): void {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    if (this.pendingBytes > 0) {
      const bytes = this.pendingBytes;
      this.pendingBytes = 0;
      this.onFlush(bytes);
    }
  }

  dispose(): void {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    this.pendingBytes = 0;
  }
}
