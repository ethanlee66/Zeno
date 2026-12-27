import fs from "node:fs";
import { buildAttention, type Attention, type AttentionSource, type DismissedTurns } from "./attention";

const IDLE_MS = 30_000;
/** While Zeno works on something, so the end shows soon after it happens. */
const BUSY_MS = 10_000;
/** While the panel is on screen. */
const WATCHED_MS = 3_000;
/** The console reports several changes in a row. */
const SETTLE_MS = 300;

export interface AttentionWatcherOptions {
  getPort: () => number;
  /** Turns the console moved back to the to-dos. Kept here because the console window is closed most of the time. */
  dismissedPath: string;
  /** null: the service does not answer. */
  onChange: (attention: Attention | null) => void;
  fetchFn?: typeof fetch;
}

function parseDismissed(raw: unknown): DismissedTurns {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  return Object.fromEntries(Object.entries(raw).filter((e): e is [string, string] => typeof e[1] === "string"));
}

/** Reads what the tray shows from the local service, also while no console window is open. */
export class AttentionWatcher {
  /** null: the service does not answer, or was not asked yet. */
  current: Attention | null = null;
  private readonly answers = new Map<string, { etag: string; body: unknown }>();
  private dismissed: DismissedTurns = {};
  private timer: NodeJS.Timeout | null = null;
  private busy = false;
  private again = false;
  private stopped = false;
  private watched = false;

  constructor(private readonly opts: AttentionWatcherOptions) {
    try { this.dismissed = parseDismissed(JSON.parse(fs.readFileSync(opts.dismissedPath, "utf-8"))); } catch { /* none yet */ }
  }

  setDismissed(raw: unknown): void {
    const next = parseDismissed(raw), text = JSON.stringify(next);
    if (text === JSON.stringify(this.dismissed)) return;
    this.dismissed = next;
    try { fs.writeFileSync(this.opts.dismissedPath, text, "utf-8"); } catch { /* kept in memory */ }
    this.refresh();
  }

  /** Reads again soon, e.g. after the console window was left. */
  refresh(): void {
    if (this.busy) this.again = true;
    else this.schedule(SETTLE_MS);
  }

  /** The panel came on screen or left it. */
  setWatched(on: boolean): void {
    if (on === this.watched) return;
    this.watched = on;
    if (!on) return;
    if (this.busy) this.again = true;
    else this.schedule(0);
  }

  stop(): void {
    this.stopped = true;
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
  }

  async poll(): Promise<void> {
    if (this.busy || this.stopped) return;
    this.busy = true;
    let attention: Attention | null = null;
    try {
      const [overview, chats, status] = await Promise.all([this.get("overview"), this.get("chat/sessions"), this.get("overview/status")]);
      attention = buildAttention({ overview, chats, status } as AttentionSource, this.dismissed, new Date());
    } catch { /* not running, restarting, or an answer of another version */ }
    this.busy = false;
    if (this.stopped) return;
    this.current = attention;
    this.opts.onChange(attention);
    const idle = attention !== null && attention.running.length === 0;
    let delay = idle ? IDLE_MS : BUSY_MS;
    if (this.watched) delay = WATCHED_MS;
    if (this.again) delay = SETTLE_MS;
    this.again = false;
    this.schedule(delay);
  }

  private schedule(ms: number): void {
    if (this.stopped) return;
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.poll(), ms);
  }

  private async get(path: string): Promise<unknown> {
    const known = this.answers.get(path);
    const res = await (this.opts.fetchFn ?? fetch)(`http://127.0.0.1:${this.opts.getPort()}/api/${path}`, {
      headers: known ? { "If-None-Match": known.etag } : {}, signal: AbortSignal.timeout(10_000),
    });
    if (res.status === 304 && known) return known.body;
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const body: unknown = await res.json();
    const etag = res.headers.get("etag");
    if (etag) this.answers.set(path, { etag, body });
    return body;
  }
}
