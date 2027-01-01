/** Local pinned items on the home tab: stores only stable item keys and pin timestamps, never content. */

export const MAX_PINNED = 100;

export interface PinWire {
  load: () => Record<string, string>;
  save: (entries: Record<string, string>) => void;
  now?: () => number;
}

export type PinnedMap = Readonly<Record<string, number>>;

function parsePinned(raw: Record<string, string>): Record<string, number> {
  const entries: [string, number][] = [];
  for (const [key, value] of Object.entries(raw)) {
    if (!key) continue;
    const ms = Number(value);
    if (Number.isFinite(ms) && ms > 0) entries.push([key, Math.trunc(ms)]);
  }
  entries.sort((a, b) => a[1] - b[1]);
  return Object.fromEntries(entries.slice(-MAX_PINNED));
}

function serializePinned(entries: PinnedMap): Record<string, string> {
  const list = Object.entries(entries)
    .filter(([key, value]) => Boolean(key) && Number.isFinite(value) && value > 0)
    .sort((a, b) => a[1] - b[1])
    .slice(-MAX_PINNED);
  return Object.fromEntries(list.map(([key, value]) => [key, String(Math.trunc(value))]));
}

export class PinStore {
  state: PinnedMap;
  private readonly wire: PinWire;
  private readonly now: () => number;
  private readonly listeners = new Set<() => void>();

  constructor(wire: PinWire) {
    this.wire = wire;
    this.now = wire.now ?? Date.now;
    this.state = parsePinned(wire.load());
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  readonly current = (): PinnedMap => this.state;

  isPinned(keys: readonly string[]): boolean {
    return keys.some((key) => this.state[key] !== undefined);
  }

  /** Pins `primaryKey`, or unpins every matching alias key when any of them is pinned. Returns the new pinned state. */
  toggle(primaryKey: string, aliasKeys: readonly string[] = []): boolean {
    const allKeys = [primaryKey, ...aliasKeys];
    if (this.isPinned(allKeys)) {
      this.unpin(allKeys);
      return false;
    }
    this.pin(primaryKey);
    return true;
  }

  pin(key: string): void {
    if (!key) return;
    this.commit({ ...this.state, [key]: this.now() });
  }

  unpin(keys: readonly string[]): void {
    let changed = false;
    const next: Record<string, number> = { ...this.state };
    for (const key of keys) {
      if (key in next) {
        delete next[key];
        changed = true;
      }
    }
    if (changed) this.commit(next);
  }

  reset(): void {
    if (Object.keys(this.state).length === 0) {
      this.wire.save({});
      return;
    }
    this.state = {};
    this.wire.save({});
    this.tell();
  }

  private commit(next: Record<string, number>): void {
    const serialized = serializePinned(next);
    this.state = parsePinned(serialized);
    this.wire.save(serialized);
    this.tell();
  }

  private tell(): void {
    this.listeners.forEach((l) => l());
  }
}
