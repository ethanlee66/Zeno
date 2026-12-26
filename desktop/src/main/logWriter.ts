import fs from "node:fs";
import path from "node:path";

/**
 * Appends to one log file without blocking the main process and keeps its last `keepBytes` once it passes `maxBytes`.
 * Everything queued while a write or a rotation runs goes out in one piece afterwards; `close()` writes what is left.
 */
export class BoundedLogWriter {
  private queue: Buffer[] = [];
  private draining: Promise<void> | null = null;
  private closed = false;

  constructor(
    private readonly filePath: string,
    private readonly maxBytes: number,
    private readonly keepBytes: number,
  ) {}

  write(chunk: Buffer | string): void {
    if (this.closed) return;
    this.queue.push(typeof chunk === "string" ? Buffer.from(chunk) : chunk);
    this.draining ??= this.drain();
  }

  async close(): Promise<void> {
    this.closed = true;
    await this.draining;
  }

  private async drain(): Promise<void> {
    while (this.queue.length > 0) {
      const batch = Buffer.concat(this.queue);
      this.queue = [];
      try { await this.append(batch); } catch { /* a full or read-only disk must not stop the service being logged */ }
    }
    this.draining = null;
  }

  /** Opens by path each time, so a file that was deleted or emptied meanwhile is picked up as it is now. */
  private async append(batch: Buffer): Promise<void> {
    await fs.promises.mkdir(path.dirname(this.filePath), { recursive: true });
    const file = await fs.promises.open(this.filePath, "a+");
    let tail: Buffer;
    try {
      await file.appendFile(batch);
      const { size } = await file.stat();
      if (size <= this.maxBytes) return;
      tail = Buffer.alloc(Math.min(this.keepBytes, size));
      const { bytesRead } = await file.read(tail, 0, tail.length, size - tail.length);
      tail = tail.subarray(0, bytesRead);
    } finally {
      await file.close();
    }
    // Written by path: Windows refuses to truncate a file that is open for appending.
    await fs.promises.writeFile(this.filePath, tail);
  }
}
