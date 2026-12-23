import fs from "node:fs";
import path from "node:path";

/** A change starts a tick this long after the first unhandled event, however many follow. */
export const CHANGE_DEBOUNCE_MS = 5_000;
/** Least time between two ticks started for a change. */
export const CHANGE_SPACING_MS = 15_000;

export type TickMode = "tick" | "prescreen";
type WatchHandle = Pick<fs.FSWatcher, "close" | "on">;
export type WatchFn = (file: string, listener: (event: string) => void) => WatchHandle;
export interface Timers { now(): number; set(fn: () => void, ms: number): unknown; clear(handle: unknown): void }

const REAL_TIMERS: Timers = {
  now: () => Date.now(),
  set: (fn, ms) => setTimeout(fn, ms),
  clear: (handle) => clearTimeout(handle as NodeJS.Timeout),
};

/** `wechat_watch_files` from state/event_state.json; null while the file is missing or unreadable (list unknown). */
export function readWechatWatchFiles(zenoRoot: string): string[] | null {
  try {
    const raw = JSON.parse(fs.readFileSync(path.join(zenoRoot, "state", "event_state.json"), "utf-8"));
    if (!raw || typeof raw !== "object") return null;
    return Array.isArray(raw.wechat_watch_files) ? raw.wechat_watch_files.filter((f: unknown) => typeof f === "string" && f !== "") : [];
  } catch {
    return null;
  }
}

export const tickArgs = (watched: boolean, changed: boolean): string[] =>
  [...(watched ? ["--wechat-watched"] : []), ...(changed ? ["--wechat-changed"] : [])];

export const changeTickDueAt = (firstChangeAtMs: number, lastChangeTickAtMs: number): number =>
  Math.max(firstChangeAtMs + CHANGE_DEBOUNCE_MS, lastChangeTickAtMs + CHANGE_SPACING_MS);

function fileIdentity(file: string): string | null {
  try {
    const st = fs.statSync(file);
    return `${st.dev}:${st.ino}`;
  } catch {
    return null;
  }
}

/**
 * One fs.watch per path. Measured on macOS: a directory watch reports nothing while WeChat keeps its database open,
 * watching the file itself works. A path that cannot be watched is simply not covered.
 */
export class PathWatchers {
  private readonly live = new Map<string, { handle: WatchHandle; identity: string }>();

  constructor(private readonly onChange: () => void, private readonly watch: WatchFn = (file, listener) => fs.watch(file, listener)) {}

  /** Match the watchers to `paths`. A newly opened one counts as a change: events before it were missed. */
  sync(paths: readonly string[]): void {
    const wanted = new Set(paths);
    for (const [file, { identity }] of this.live) {
      if (!wanted.has(file) || fileIdentity(file) !== identity) this.drop(file);
    }
    for (const file of wanted) {
      if (!this.live.has(file) && this.open(file)) this.onChange();
    }
  }

  covers(paths: readonly string[]): boolean { return paths.every((file) => this.live.has(file)); }

  close(): void { for (const file of [...this.live.keys()]) this.drop(file); }

  private open(file: string): boolean {
    const identity = fileIdentity(file);
    if (identity === null) return false;
    try {
      const handle = this.watch(file, (event) => {
        if (this.live.get(file)?.handle !== handle) return;
        // macOS also reports `rename` for a write in place; only a moved or replaced file needs a new watcher.
        if (event === "rename" && fileIdentity(file) !== identity) this.drop(file);
        this.onChange();
      });
      handle.on("error", () => { if (this.live.get(file)?.handle === handle) this.drop(file); });
      this.live.set(file, { handle, identity });
      return true;
    } catch {
      return false;
    }
  }

  private drop(file: string): void {
    const entry = this.live.get(file);
    this.live.delete(file);
    try { entry?.handle.close(); } catch { /* ignore */ }
  }
}

export interface TickHooks {
  /** Start the job; false when nothing was started. Every started run must end in `onExit()`. */
  run: (mode: TickMode, changed: boolean) => boolean;
  /** Whether automatic ticks may run now (enabled in the config, boot hold over). Manual runs ignore it. */
  autoAllowed: () => boolean;
}

/** Decides when the single prescreen job runs: scheduled ticks, ticks after a change, and "run now". */
export class TickScheduler {
  private running: TickMode | null = null;
  private firstChangeAtMs: number | null = null;
  private lastChangeTickAtMs = Number.NEGATIVE_INFINITY;
  private manualPending = false;
  private timer: unknown = null;
  private stopped = false;

  constructor(private readonly hooks: TickHooks, private readonly timers: Timers = REAL_TIMERS) {}

  noteChange(): void {
    if (this.stopped) return;
    this.firstChangeAtMs ??= this.timers.now();
    this.arm();
  }

  /** The regular pass; also takes over a remembered change or manual run. */
  pass(): void {
    if (this.stopped || this.running) return;
    if (this.manualPending && this.startManual()) return;
    this.startTick();
  }

  /** "Run now": waits for a running tick; false only when a manual run is already going or could not start. */
  runNow(): boolean {
    if (this.stopped || this.running === "prescreen") return false;
    if (this.running) { this.manualPending = true; return true; }
    return this.startManual();
  }

  onExit(): void {
    this.running = null;
    if (this.stopped || (this.manualPending && this.startManual())) return;
    this.arm();
  }

  stop(): void {
    this.stopped = true;
    this.firstChangeAtMs = null;
    this.manualPending = false;
    this.disarm();
  }

  private arm(): void {
    if (this.timer !== null || this.running || this.firstChangeAtMs === null) return;
    const due = changeTickDueAt(this.firstChangeAtMs, this.lastChangeTickAtMs);
    this.timer = this.timers.set(() => { this.timer = null; this.startTick(); }, Math.max(0, due - this.timers.now()));
  }

  private disarm(): void {
    if (this.timer !== null) this.timers.clear(this.timer);
    this.timer = null;
  }

  private startManual(): boolean {
    if (!this.start("prescreen", false)) return false;
    this.manualPending = false;
    return true;
  }

  /** When nothing starts, a remembered change waits for the next pass. */
  private startTick(): void {
    if (this.stopped || this.running || !this.hooks.autoAllowed()) return;
    const changed = this.firstChangeAtMs !== null;
    if (!this.start("tick", changed) || !changed) return;
    this.firstChangeAtMs = null;
    this.lastChangeTickAtMs = this.timers.now();
  }

  private start(mode: TickMode, changed: boolean): boolean {
    if (!this.hooks.run(mode, changed)) return false;
    this.running = mode;
    this.disarm();
    return true;
  }
}
