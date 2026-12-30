/** Keeps a started task in step with the computer: reads it again and again, sends to it, stops it. */

import { MAIN, parseQueue, type Queue } from "./chat.ts";
import { runnerTakesSteer, sessionFields, taskFields, type Picked } from "./engine.ts";
import type { Attachment } from "./files.ts";
import { parseCard, str, type Card, type Json } from "./model.ts";
import { Reloader } from "./reloader.ts";
import type { Reply } from "./results.ts";
import {
  EVENTS,
  keepSame,
  lastSeq,
  linesOf,
  mergeEvents,
  ownerText,
  parseReading,
  type Line,
  type Reading,
  type SessionEvent,
} from "./session.ts";

export interface TalkWire {
  get: (path: string) => Promise<Reply>;
  /** `slow`: the computer may start a session before it answers. `sendId`: it takes the same id only once. */
  post: (path: string, body: Json, slow?: boolean, sendId?: string) => Promise<Reply>;
  wait: (ms: number) => Promise<void>;
  newId: () => string;
}
/** What the conversation tells its screen. */
export interface TalkEvents {
  show: (s: TalkState) => void;
  /** The computer has the message; it can leave the input if it is still there. */
  taken: (text: string, files: Attachment[]) => void;
  /** A message goes back into the input. */
  give: (text: string, files: Attachment[]) => void;
  /** The card after a message; another one when the to-do goes on in a new session. */
  card: (card: Card) => void;
}
export interface TalkTask {
  domain: string;
  id: string;
  todoId: string | null;
  prompt: string;
}
/** Names a session for `/api/sessions/*`: by its to-do or, without one, by itself. Never by both. */
export const scopeOf = ({ domain, id, todoId }: Pick<TalkTask, "domain" | "id" | "todoId">): Record<string, string> =>
  todoId ? { domain, todo_id: todoId } : { domain, proposal_id: id };

/** Files for a task are uploaded to the main chat, which always exists; the task gets its own copies. */
export const TASK_FILES = MAIN;
export const inputsOf = (files: Attachment[]): Json =>
  files.length ? { extra_inputs: files.map((f) => ({ session: f.session ?? TASK_FILES, id: f.id })) } : {};

/** What the owner sends: a text, files, or both. */
export interface Outgoing {
  text: string;
  files: Attachment[];
}
const isSame = (a: Outgoing, b: Outgoing): boolean =>
  a.text === b.text && a.files.length === b.files.length && a.files.every((f, i) => f.id === b.files[i]?.id);
/** Whether `raw` is that message as the computer keeps it: with files it names them below the text, and has words of
 *  its own when there was no text. */
function isIt({ text, files }: Outgoing, raw: string): boolean {
  if (!files.length) return raw.trim() === text;
  return files.every((f) => raw.includes(f.name)) && (!text || ownerText(raw, true) === text);
}

/** The last message without an answer, kept while the app runs: the same one goes out with the same id. */
export interface Unanswered {
  last: (Outgoing & { id: string }) | null;
}

/** `unsure`: no answer came, the message may have arrived. */
export type TalkNotice =
  | "stopFailed"
  | "notAllowed"
  | "queueFull"
  | "failed"
  | "unsure"
  | "steerRelease"
  | "steerSettings"
  | "steerQueued";

const STEER_NOTICES: readonly TalkNotice[] = ["steerRelease", "steerSettings", "steerQueued"];
function steerRefusedNotice(code: string): TalkNotice {
  if (code === "release") return "steerRelease";
  if (code === "new_settings") return "steerSettings";
  return "steerQueued";
}
export interface TalkState {
  reading: Reading | null;
  lines: Line[];
  /** Reads in a row without an answer. */
  failures: number;
  queue: Queue;
  /** On its way to the computer. */
  outgoing: Outgoing | null;
  stopping: boolean;
  notice: TalkNotice | null;
  /** The computer's own words for `notice`. */
  detail: string;
  /** Messages the computer took from here. */
  sent: number;
  /** Chosen for the next message, not said to the computer yet. */
  picked: Picked;
}

/** What a task looked like when it was last open; reading goes on from there. */
export interface SeenTalk {
  reading: Reading;
  lines: Line[];
  events: SessionEvent[];
  picked?: Picked;
}

const LIVE_MS = 2000;
/** The task may also be continued on the computer. */
const IDLE_MS = 15_000;
const BACKOFF_MS = [2000, 4000, 8000, 15_000, 30_000];

export class Talk {
  state: TalkState = {
    reading: null,
    lines: [],
    failures: 0,
    queue: { items: [], paused: false, reason: "" },
    outgoing: null,
    stopping: false,
    notice: null,
    detail: "",
    sent: 0,
    picked: undefined,
  };
  private readonly task: TalkTask;
  private readonly wire: TalkWire;
  private readonly tell: TalkEvents;
  private readonly unanswered: Unanswered;
  private readonly reader: Reloader<Reading>;
  private events: SessionEvent[] = [];
  private watching = false;
  private looping = false;
  private closed = false;
  /** One more look after the end: the result is stored a moment later. */
  private onceMore = false;
  private todoGone = false;
  /** The turn count when a message got no answer. */
  private doubtAt = 0;
  private wake: (() => void) | null = null;

  constructor(task: TalkTask, wire: TalkWire, tell: TalkEvents, unanswered: Unanswered, seen?: SeenTalk) {
    this.task = task;
    this.wire = wire;
    this.tell = tell;
    this.unanswered = unanswered;
    if (seen) {
      this.events = seen.events;
      this.state = { ...this.state, reading: seen.reading, lines: seen.lines, picked: seen.picked };
    }
    this.reader = new Reloader(
      () => this.fetch(),
      (reading) => this.take(reading),
    );
  }

  seen(): SeenTalk | null {
    const { reading, lines, picked } = this.state;
    return reading && { reading, lines, events: this.events, picked };
  }

  close(): void {
    this.closed = true;
    this.watching = false;
    this.reader.close();
    this.wake?.();
  }

  /** Reads on while the conversation is in view. */
  watch(on: boolean): void {
    this.watching = on && !this.closed;
    if (!on) this.wake?.();
    else if (!this.looping) void this.loop();
  }

  /** Something may have changed: reads now instead of at the next turn. */
  refresh(): void {
    if (this.wake) this.wake();
    else void this.reader.reload();
  }

  pickModel(picked: Picked): void {
    this.set({ picked });
  }

  /** Sends to the task. The message comes back when the computer does not take it. `now`: the card whose session
   *  goes on; `null` when the to-do starts anew. */
  async send(raw: string, now: Card | null, files: Attachment[] = [], suggestion = false): Promise<void> {
    const message = { text: raw.trim(), files };
    if ((!message.text && !files.length) || this.state.outgoing !== null || this.closed) return;
    const { last } = this.unanswered;
    const id = last && isSame(last, message) ? last.id : this.wire.newId();
    this.unanswered.last = { ...message, id };
    this.doubtAt = this.askedTurns();
    this.set({ outgoing: message, notice: null, detail: "" });
    const { picked } = this.state;
    const reply = await this.post(message, id, now, suggestion);
    this.set({ outgoing: null });
    const taken = reply?.body.code === "already_sent" || (reply?.status === 200 && reply.body.ok !== false);
    if (taken) {
      if (this.state.picked === picked) this.set({ picked: undefined });
      this.arrived(message);
      const refused = str(reply?.body.steer_refused).trim();
      if (refused) this.set({ notice: steerRefusedNotice(refused), detail: "" });
    } else this.refused(message, reply);
    if (reply?.body.queue) this.set({ queue: parseQueue(reply.body.queue) });
    const card = taken ? parseCard(reply?.body.proposal) : null;
    if (card) this.tell.card(card);
    this.refresh();
    if (!reply?.body.queue) await this.loadQueue();
  }

  async stop(): Promise<void> {
    if (this.state.stopping) return;
    this.set({ stopping: true, notice: null, detail: "" });
    const { domain, id } = this.task;
    const reply = await this.wire.post("/api/proposals/session/stop", { domain, id });
    await Promise.all([this.reader.reload(), this.loadQueue()]);
    const failed = reply?.status !== 200 && this.state.reading?.phase === "running";
    this.set({ stopping: false });
    if (failed) this.set({ notice: "stopFailed", detail: str(reply?.body.error).trim() });
  }

  /** `edit`: the message goes back into the input. */
  async removeQueued(itemId: string, edit: boolean): Promise<void> {
    const item = this.state.queue.items.find((i) => i.id === itemId);
    if (item?.steering) return;
    const reply = await this.wire.post("/api/sessions/queue/remove", { ...this.scope(), id: itemId });
    if (reply?.status === 200 || reply?.body.queue) this.set({ queue: parseQueue(reply.body.queue) });
    // Without an answer only the line itself tells whether the message left it.
    const known = reply?.status === 200 || Boolean(reply?.body.queue) || (await this.loadQueue());
    const left = !this.state.queue.items.some((i) => i.id === itemId);
    const removed = known && left && (reply === null || reply.status === 200);
    if (edit && item && removed) this.tell.give(item.text, item.files);
  }

  async resumeQueue(): Promise<void> {
    const reply = await this.wire.post("/api/sessions/queue/resume", this.scope(), true);
    if (reply?.status === 200) this.set({ queue: parseQueue(reply.body.queue) });
    else await this.loadQueue();
    this.refresh();
  }

  private set(patch: Partial<TalkState>): void {
    if (this.closed) return;
    this.state = { ...this.state, ...patch };
    this.tell.show(this.state);
  }
  private scope(): Record<string, string> {
    return scopeOf(this.todoGone ? { ...this.task, todoId: null } : this.task);
  }

  private modelFields(now: Card | null): Json {
    const { picked } = this.state;
    if (this.task.todoId && !this.todoGone) return taskFields(picked, now !== null);
    // By itself a session stays with its program.
    return picked && picked.runnerId === now?.engine?.runnerId ? sessionFields(picked) : {};
  }
  private isRunning(now: Card | null): boolean {
    const phase = this.state.reading?.phase;
    if (phase !== undefined && phase !== "unreadable") return phase === "running";
    return now?.running === true || now?.status === "executing";
  }

  private async post({ text, files }: Outgoing, sendId: string, now: Card | null, suggestion: boolean): Promise<Reply> {
    const runnerId = now?.engine?.runnerId ?? this.state.reading?.card?.engine?.runnerId;
    // A running turn takes no files; the message then waits for its end.
    const steer = !suggestion && !files.length && this.isRunning(now) && (!runnerId || runnerTakesSteer(runnerId));
    const extra: Json = { ...inputsOf(files), ...(suggestion ? { suggestion: true } : {}), ...(steer ? { steer: true } : {}) };
    const send = () => {
      const body = { ...this.scope(), message: text, ...extra, ...this.modelFields(now) };
      return this.wire.post("/api/sessions/send", body, true, sendId);
    };
    const reply = await send();
    if (reply?.status !== 404 || !this.task.todoId || this.todoGone) return reply;
    // The to-do is gone, its session is not.
    this.todoGone = true;
    return send();
  }

  private arrived({ text, files }: Outgoing): void {
    this.unanswered.last = null;
    this.tell.taken(text, files);
    this.set({ notice: null, detail: "", sent: this.state.sent + 1 });
  }

  private refused({ text, files }: Outgoing, reply: Reply): void {
    this.tell.give(text, files);
    if (!reply) {
      this.set({ notice: "unsure", detail: "" });
      return;
    }
    // Refused for good: once more is a new message.
    this.unanswered.last = null;
    if (reply.status === 401 || reply.status === 403) this.set({ notice: "notAllowed", detail: "" });
    else if (reply.body.code === "queue_full") this.set({ notice: "queueFull", detail: "" });
    else this.set({ notice: "failed", detail: str(reply.body.error).trim() });
  }

  private askedTurns(): number {
    const said = this.state.reading?.said ?? [];
    return said.reduce((max, s) => (s.role === "user" ? Math.max(max, s.turn) : max), 0);
  }
  /** The message without an answer shows up after all. */
  private settleDoubt(): void {
    const { last } = this.unanswered;
    if (this.state.notice !== "unsure" || !last) return;
    const said = this.state.reading?.said ?? [];
    const asked = said.some(
      (s) => s.role === "user" && (s.turn > this.doubtAt || (s.steer && s.turn >= this.doubtAt)) && isIt(last, s.text),
    );
    const waits = this.state.queue.items.some((i) =>
      last.files.length ? last.files.every((f) => i.files.some((q) => q.id === f.id)) : i.text.trim() === last.text,
    );
    if (asked || waits) this.arrived(last);
  }

  private async loop(): Promise<void> {
    this.looping = true;
    while (this.watching) {
      await this.reader.reload();
      if (!this.watching) break;
      const paused = new Promise<void>((resolve) => (this.wake = resolve));
      await Promise.race([this.wire.wait(this.pauseMs()), paused]);
      this.wake = null;
    }
    this.looping = false;
  }

  private pauseMs(): number {
    const { failures, reading, queue } = this.state;
    if (failures > 0) return BACKOFF_MS[Math.min(failures, BACKOFF_MS.length) - 1] ?? IDLE_MS;
    const next = queue.items.length > 0 && !queue.paused;
    if (reading?.phase === "running" || next || this.onceMore) {
      this.onceMore = false;
      return LIVE_MS;
    }
    return IDLE_MS;
  }

  private async fetch(): Promise<Reading | null> {
    const { domain, id } = this.task;
    const query = `domain=${encodeURIComponent(domain)}&id=${encodeURIComponent(id)}`;
    const after = lastSeq(this.events);
    return parseReading(await this.wire.get(`/api/proposals/session/events?${query}&after_seq=${after}&limit=${EVENTS}`));
  }

  private take(reading: Reading | null): void {
    if (this.closed) return;
    if (!reading) {
      this.set({ failures: this.state.failures + 1 });
      return;
    }
    const before = this.state.reading;
    if (before && before.sessionId !== reading.sessionId && this.events.length > 0) {
      // Another session: its events have to be read from the start.
      this.events = [];
      void this.reader.reload();
      return;
    }
    for (const e of reading.events) if (e.kind === "rewind" && e.from > 0) this.doubtAt = Math.min(this.doubtAt, e.from - 1);
    this.events = mergeEvents(this.events, reading.events);
    const lines = keepSame(this.state.lines, linesOf(reading, this.events, this.task.prompt));
    const ended = before?.phase === "running" && reading.phase !== "running";
    if (ended) this.onceMore = true;
    const clearSteer = ended && this.state.notice !== null && STEER_NOTICES.includes(this.state.notice);
    this.set({
      reading: { ...reading, events: [] },
      lines,
      failures: 0,
      ...(clearSteer ? { notice: null, detail: "" } : {}),
    });
    this.settleDoubt();
    const moved = before?.phase !== reading.phase || before.turns !== reading.turns;
    if (moved || this.state.queue.items.length > 0) void this.loadQueue();
  }

  /** Whether the line is known now. */
  private async loadQueue(): Promise<boolean> {
    if (this.closed) return false;
    const query = Object.entries(this.scope()).map(([k, v]) => `${k}=${encodeURIComponent(v)}`);
    const reply = await this.wire.get(`/api/sessions/queue?${query.join("&")}`);
    if (reply?.status !== 200) return false;
    this.set({ queue: parseQueue(reply.body.queue) });
    this.settleDoubt();
    return true;
  }
}
