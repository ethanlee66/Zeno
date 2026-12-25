/** Runs one load at a time. A reload asked for while one runs starts after it, so its data is newer than the request;
 *  many such requests share that one run. */
export class Reloader<T> {
  private current: Promise<boolean> | null = null;
  private next: Promise<boolean> | null = null;
  private epoch = 0;
  private closed = false;
  private readonly load: () => Promise<T | null>;
  private readonly apply: (value: T | null) => void;
  constructor(load: () => Promise<T | null>, apply: (value: T | null) => void) {
    this.load = load;
    this.apply = apply;
  }

  /** Resolves to whether fresh data was applied. */
  reload(): Promise<boolean> {
    if (this.closed) return Promise.resolve(false);
    if (!this.current) {
      this.current = this.run().finally(() => {
        this.current = null;
      });
      return this.current;
    }
    this.next ??= this.current.then(() => {
      this.next = null;
      return this.reload();
    });
    return this.next;
  }
  /** Drops the result of the load in progress: something newer is on screen. */
  invalidate(): void {
    this.epoch++;
  }
  close(): void {
    this.closed = true;
    this.epoch++;
  }

  private async run(): Promise<boolean> {
    const epoch = this.epoch;
    const value = await this.load().catch(() => null);
    if (epoch !== this.epoch) return false;
    this.apply(value);
    return value !== null;
  }
}
