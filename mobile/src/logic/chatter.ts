/** Keeps one chat in step with the computer: loads it, sends, follows the running reply and survives lost connections. */

import {
  MAIN,
  STEER_MAX,
  adoptKeys,
  validKeys,
  applyFrame,
  foundRun,
  movedOut,
  newRun,
  parsePage,
  parseQueue,
  parseSession,
  type Message,
  type Queue,
  type Run,
  type Session,
} from "./chat.ts";
import { chatFields, type Choice, type Picked } from "./engine.ts";
import type { Attachment } from "./files.ts";
import { obj, str, type Json } from "./model.ts";
import type { Reply } from "./results.ts";

export interface Stream {
  /** How it ended: the answer's status, or `null` when none arrived. 200 also when it broke off midway. */
  ended: Promise<Reply>;
  close: () => void;
}
export interface Wire {
  get: (path: string) => Promise<Reply>;
  /** `sendId`: the computer takes a message with the same id only once. */
  post: (path: string, body: Json, sendId?: string) => Promise<Reply>;
  stream: (
    path: string,
    body: Json,
    sendId: string | null,
    onFrame: (event: string, data: unknown, seq: number) => void,
  ) => Stream;
  wait: (ms: number) => Promise<void>;
  newId: () => string;
  now: () => number;
}

/** What went wrong; most of them also bring a text back into the input. */
export type Notice = "stopFailed" | "busy" | "notAllowed" | "unreachable" | "failed" | "notDelivered";
/** Whether the archive of the main chat has more. `none`: this chat has no archive, or its beginning is reached. */
export type Earlier = "more" | "loading" | "failed" | "none";
export interface ChatState {
  messages: Message[];
  /** From the archive; they come before `messages`. */
  older: Message[];
  earlier: Earlier;
  title: string;
  domain: string;
  /** `null`: not known yet. */
  loaded: boolean | null;
  run: Run | null;
  /** The reply goes on, but the phone can't hear it right now. */
  broken: boolean;
  stopping: boolean;
  /** Added to the running reply, not taken in yet. */
  adding: string[];
  queue: Queue;
  notice: Notice | null;
  /** The computer's own words for `notice`. */
  detail: string;
  /** The model this chat stays with; `null` follows the default. */
  engine: Choice | null;
  /** Chosen for the next message, not said to the computer yet. */
  picked: Picked;
}

const RETRY_MS = [400, 1000, 2000, 4000];
/** A message that never reached the computer goes back into the input after about this long. */
const SEND_TRIES = 8;
const POST_TRIES = 3;
const DISPATCH_TRIES = 10;
const PAGE = 30;
/** Pages without anything to show are skipped, but not endlessly at one tap. */
const PAGE_TRIES = 10;

const idsOf = (files: Attachment[]): Json => (files.length ? { attachment_ids: files.map((f) => f.id) } : {});
const sameness = (text: string, files: Attachment[]): string => [text, ...files.map((f) => f.id)].join("\n");

/** What a chat looked like when it was last open; shown until the computer has answered. */
export type SeenChat = Pick<ChatState, "messages" | "title" | "domain" | "engine"> & Partial<Pick<ChatState, "picked">>;

interface Adding {
  text: string;
  id: string;
}

export class Chatter {
  readonly id: string;
  state: ChatState;
  private readonly wire: Wire;
  private readonly show: (s: ChatState) => void;
  /** Gives a message back for editing and sending again. */
  private readonly giveBack: (text: string, files: Attachment[]) => void;
  private stream: Stream | null = null;
  private closed = false;
  private keys: Record<string, string> = {};
  /** Runs heard to their end; `active` may still name them for a moment. */
  private readonly over = new Set<string>();
  private adding: Adding[] = [];
  private readonly early = new Map<string, Json>();
  /** The last message that got no answer: maybe the computer has it, so the same one keeps its id. */
  private unanswered: { message: string; id: string } | null = null;
  /** The id of the message being answered. */
  private asked = "";
  private stored: Session | null = null;
  /** Where the next older page ends; null for the newest page. */
  private cursor: string | null = null;
  private pages = 0;
  /** Goes up when the archive has to be read from its end again. */
  private restarts = 0;
  private loads = 0;
  private checking = false;
  private wake: (() => void) | null = null;

  constructor(
    id: string,
    domain: string,
    wire: Wire,
    show: (s: ChatState) => void,
    giveBack: (text: string, files: Attachment[]) => void,
    seen?: SeenChat,
  ) {
    this.id = id;
    this.wire = wire;
    this.show = show;
    this.giveBack = giveBack;
    this.state = {
      messages: [],
      older: [],
      earlier: "none",
      title: "",
      domain,
      loaded: null,
      run: null,
      broken: false,
      stopping: false,
      adding: [],
      queue: { items: [], paused: false, reason: "" },
      notice: null,
      detail: "",
      engine: null,
      picked: undefined,
      ...seen,
    };
  }

  close(): void {
    this.closed = true;
    this.stream?.close();
    this.wake?.();
  }

  /** Reads the stored chat, the line, and whether a reply is being written right now. */
  async load(): Promise<void> {
    if (this.closed || this.state.run) return;
    await Promise.all([this.loadStored(), this.loadQueue(), this.check()]);
  }

  /** The connection is back, or the app is in front again. */
  resume(): void {
    if (this.wake) this.wake();
    else void this.load();
  }

  /** Follows a reply that was started elsewhere: on the computer, from the line, by a helper. */
  async check(): Promise<boolean> {
    if (this.closed || this.checking || this.state.run) return false;
    this.checking = true;
    const reply = await this.wire.get(`/api/chat/active?session_id=${encodeURIComponent(this.id)}`);
    this.checking = false;
    const run = reply?.status === 200 ? foundRun(reply.body.run) : null;
    if (!run || this.closed || this.state.run || this.over.has(run.id)) return false;
    this.set({ run });
    void this.loadQueue();
    // A changed message takes the place of stored ones.
    void this.loadStored(true);
    void this.follow(null);
    return true;
  }

  send(raw: string, files: Attachment[] = []): void {
    const text = raw.trim();
    if ((!text && !files.length) || this.closed) return;
    this.set({ notice: null, detail: "" });
    if (this.state.run) {
      void this.add(text, files);
      return;
    }
    const id = this.sendId(text, files);
    this.asked = id;
    this.set({ run: newRun(id, text, this.wire.now(), files) });
    void this.follow(id);
  }

  pickModel(picked: Picked): void {
    this.set({ picked });
  }

  /** Loads messages from before those the stored chat still has. */
  async loadEarlier(): Promise<void> {
    if (this.closed || !["more", "failed"].includes(this.state.earlier)) return;
    this.set({ earlier: "loading" });
    for (let i = 0; i < PAGE_TRIES; i++) {
      const { restarts } = this;
      const before = this.cursor ? `&before=${encodeURIComponent(this.cursor)}` : "";
      const reply = await this.wire.get(`/api/chat/main/history?limit=${PAGE}${before}`);
      if (this.closed) return;
      if (this.restarts !== restarts) continue;
      if (reply?.status !== 200) {
        if (reply?.body.code === "invalid_cursor") this.cursor = null;
        this.set({ earlier: "failed" });
        return;
      }
      const page = parsePage(reply.body, [...this.state.older, ...this.state.messages], ++this.pages);
      this.cursor = page.before;
      this.set({ older: [...page.messages, ...this.state.older] });
      if (!page.before) {
        this.set({ earlier: "none" });
        return;
      }
      if (page.messages.length) break;
    }
    this.set({ earlier: "more" });
  }

  async stop(): Promise<void> {
    const run = this.state.run;
    if (!run || this.state.stopping) return;
    this.set({ stopping: true });
    const cancel = this.wire.post("/api/chat/cancel", { session_id: this.id });
    if (!run.id) {
      // Not known to have arrived: the owner gets the text back at once.
      this.handBack(run, null);
      this.stream?.close();
      this.wake?.();
      return;
    }
    const reply = await cancel;
    if (reply?.status !== 200 && this.state.run) this.set({ stopping: false, notice: "stopFailed", detail: "" });
  }

  async removeQueued(itemId: string, edit: boolean): Promise<void> {
    const item = this.state.queue.items.find((i) => i.id === itemId);
    const reply = await this.wire.post("/api/chat/queue/remove", { session_id: this.id, id: itemId });
    if (reply?.status === 200) {
      this.takeQueue(reply.body.queue);
      if (edit && item) this.giveBack(item.text, item.files);
    } else {
      await this.loadQueue();
    }
  }

  async resumeQueue(): Promise<void> {
    const reply = await this.wire.post("/api/chat/queue/resume", { session_id: this.id });
    if (reply?.status === 200) this.takeQueue(reply.body.queue);
    await this.awaitDispatch();
  }

  private sendId(text: string, files: Attachment[]): string {
    const known = this.unanswered?.message === sameness(text, files) ? this.unanswered.id : null;
    this.unanswered = null;
    return known ?? this.wire.newId();
  }

  private set(patch: Partial<ChatState>): void {
    if (this.closed) return;
    this.state = { ...this.state, ...patch };
    this.show(this.state);
  }

  /** `besideRun`: the open run has only just begun, so it can't be in the answer. */
  private async loadStored(besideRun = false): Promise<void> {
    const turn = ++this.loads;
    const runBefore = this.state.run;
    const reply = await this.wire.get(`/api/chat/session?id=${encodeURIComponent(this.id)}`);
    // A run started meanwhile is not in this answer; one that was open before may be in it twice.
    if (turn !== this.loads || (!besideRun && runBefore && this.state.run === runBefore)) return;
    const session = reply?.status === 200 ? parseSession(reply.body.session ?? reply.body) : null;
    if (!session) {
      // A new topic exists on the computer from its first message on.
      const isNew = reply?.status === 404;
      this.set({ loaded: isNew || (this.state.loaded ?? false) });
      return;
    }
    const known = this.stored ? validKeys(this.keys, this.stored.messages, session.messages) : this.keys;
    this.keepMoved(session);
    this.keys = adoptKeys(this.state.messages, session.messages, known);
    this.set({ messages: this.shown(session.messages), title: session.title, domain: session.domain, engine: session.engine, loaded: true });
  }

  private readonly shown = (messages: Message[]): Message[] =>
    messages.map((m) => ({ ...m, key: this.keys[m.key] ?? m.key }));

  /** Messages that moved to the archive since the last load stay on screen, right before the stored ones. */
  private keepMoved(session: Session): void {
    const last = this.stored;
    this.stored = session;
    if (this.id !== MAIN || !session.archived) return;
    if (!last) {
      this.set({ earlier: "more" });
      return;
    }
    const moved = movedOut(last, session);
    if (moved) {
      if (moved.length) this.set({ older: [...this.state.older, ...this.shown(moved)] });
      if (!last.archived) this.set({ earlier: this.state.older.length ? "none" : "more" });
      return;
    }
    this.restarts++;
    this.cursor = null;
    this.set({ older: [], earlier: this.state.earlier === "loading" ? "loading" : "more" });
  }

  private async loadQueue(): Promise<void> {
    const reply = await this.wire.get(`/api/chat/queue?session_id=${encodeURIComponent(this.id)}`);
    if (reply?.status === 200) this.takeQueue(reply.body.queue);
  }
  private takeQueue(raw: unknown): void {
    this.set({ queue: parseQueue(raw) });
  }

  /** Hears a reply to its end. `sendId`: the message still has to be handed over. */
  private async follow(sendId: string | null): Promise<void> {
    let unheard = sendId;
    let tries = 0;
    while (!this.closed) {
      const run = this.state.run;
      if (!run) return;
      if (run.phase !== "open") break;
      const heard = run.seq;
      this.stream = unheard ? this.ask(run, unheard) : this.attach(run);
      const end = await this.stream.ended;
      this.stream = null;
      const now = this.state.run;
      if (this.closed || !now) return;
      if (now.phase !== "open") break;
      if (now.seq > heard) {
        tries = 0;
        unheard = null;
      }
      if (unheard && end && end.status !== 200) {
        this.refused(now, end);
        return;
      }
      tries++;
      if (unheard && tries >= SEND_TRIES) {
        this.handBack(now, "unreachable");
        return;
      }
      if (tries > 1) this.set({ broken: true });
      await this.pause(RETRY_MS[Math.min(tries, RETRY_MS.length) - 1] ?? 4000);
    }
    if (!this.closed) this.finish();
  }

  private ask(run: Run, sendId: string): Stream {
    const { domain, picked } = this.state;
    const body = {
      domain,
      message: run.user.text,
      session_id: this.id,
      ...idsOf(run.user.files),
      ...chatFields(picked),
    };
    return this.wire.stream("/api/chat/ask", body, sendId, (event, data, seq) => {
      this.keepModel(picked);
      this.onFrame(event, data, seq);
    });
  }
  /** The computer took the message; the chat stays with the model that came with it. */
  private keepModel(said: Picked): void {
    if (said !== undefined && this.state.picked === said) this.set({ engine: said, picked: undefined });
  }
  private attach(run: Run): Stream {
    const body: Json = { session_id: this.id, after_seq: run.seq };
    if (run.id) body.run_id = run.id;
    return this.wire.stream("/api/chat/attach", body, null, this.onFrame);
  }

  private readonly onFrame = (event: string, data: unknown, seq: number): void => {
    const before = this.state.run;
    if (this.closed || !before) return;
    if (event === "run_started" && before.id && str(obj(data).run_id) !== before.id) {
      this.replaced(before, data);
      return;
    }
    const run = applyFrame(before, event, data, seq);
    if (run === before) return;
    if (event === "steer") this.settleAdded(obj(data));
    // The added texts may have changed the run as well.
    const added = this.state.run?.reply.added ?? [];
    const reply = run.phase === "open" ? { ...run.reply, added } : run.reply;
    this.set({ run: { ...run, reply }, broken: false });
  };

  /** The reply being followed ended unheard and the next one runs already. */
  private replaced(old: Run, data: unknown): void {
    const next = foundRun(data);
    if (!next) return;
    this.over.add(old.id);
    this.returnAdded(old.reply.added.map((a) => a.text));
    this.set({ messages: [...this.state.messages, old.user, { ...old.reply, state: "done" }], run: next, broken: false });
    void this.loadStored(true);
    void this.loadQueue();
  }

  /** Waits, unless the connection comes back or the chat is closed first. */
  private async pause(ms: number): Promise<void> {
    await Promise.race([this.wire.wait(ms), new Promise<void>((resolve) => (this.wake = resolve))]);
    this.wake = null;
  }

  /** The computer answered, but did not take the message. */
  private refused(run: Run, { status, body }: NonNullable<Reply>): void {
    const code = str(body.code);
    if (code === "already_sent") {
      this.set({ run: null, broken: false });
      void this.load();
      return;
    }
    if (status === 401 || status === 403) this.handBack(run, "notAllowed");
    else if (code === "session_busy") this.handBack(run, "busy");
    else this.handBack(run, "failed", str(body.error).trim());
  }

  private handBack(run: Run, notice: Notice | null, detail = ""): void {
    // Stopped before it was known to have arrived, or never answered.
    if (notice === null || notice === "unreachable") {
      this.unanswered = { message: sameness(run.user.text, run.user.files), id: this.asked };
    }
    this.set({ run: null, broken: false, stopping: false, notice, detail });
    this.giveBack(run.user.text, run.user.files);
    this.returnAdded();
    void this.load();
  }

  private finish(): void {
    const run = this.state.run;
    if (!run) return;
    if (run.id) this.over.add(run.id);
    if (run.phase === "ended" && !run.kept) {
      this.handBack(run, run.code === "session_busy" ? "busy" : "failed", run.reply.error);
      return;
    }
    const heard = run.phase === "ended" ? [run.user, run.reply] : [];
    this.set({ messages: [...this.state.messages, ...heard], run: null, broken: false, stopping: false });
    this.returnAdded(run.reply.added.map((a) => a.text));
    void this.loadStored();
    void this.loadQueue().then(() => this.awaitDispatch());
  }

  /** The next message in line starts by itself within a few seconds. */
  private async awaitDispatch(): Promise<void> {
    for (let i = 0; i < DISPATCH_TRIES; i++) {
      const { queue, run } = this.state;
      if (this.closed || run || queue.paused || !queue.items.length) return;
      await this.wire.wait(1000);
      if (await this.check()) return;
    }
  }

  /** Into the running reply if the engine can take it, otherwise in line behind it. */
  private async add(text: string, files: Attachment[]): Promise<void> {
    if (files.length || [...text].length > STEER_MAX || !this.state.run?.id) {
      await this.enqueue(text, files);
      return;
    }
    const entry: Adding = { text, id: "" };
    this.adding.push(entry);
    this.showAdding();
    const id = this.wire.newId();
    const reply = await this.postAgain("/api/chat/steer", { session_id: this.id, message: text }, id);
    if (!this.adding.includes(entry)) return;
    if (reply?.body.code === "already_sent") return;
    if (reply?.status === 200 && reply.body.ok !== false) {
      entry.id = str(reply.body.steer_id);
      const early = this.early.get(entry.id);
      if (early) this.settleAdded(early);
      else if (!this.state.run) this.returnAdded();
      return;
    }
    this.drop(entry);
    if (reply) {
      await this.enqueue(text);
    } else {
      this.unanswered = { message: sameness(text, []), id };
      this.undelivered(text);
    }
  }

  private settleAdded(data: Json): void {
    const id = str(data.steer_id);
    const entry = this.adding.find((a) => a.id && a.id === id);
    if (!entry) {
      this.early.set(id, data);
      return;
    }
    this.drop(entry);
    const run = this.state.run;
    if (data.status === "delivered") {
      const at = typeof data.steer_at === "number" ? data.steer_at : 0;
      if (run) this.set({ run: { ...run, reply: { ...run.reply, added: [...run.reply.added, { text: entry.text, at }] } } });
    } else if (data.status === "deferred") {
      void this.enqueue(entry.text);
    } else {
      this.undelivered(entry.text);
    }
  }

  private async enqueue(text: string, files: Attachment[] = []): Promise<void> {
    const body = { session_id: this.id, text, domain: this.state.domain, ...idsOf(files) };
    const id = this.sendId(text, files);
    const reply = await this.postAgain("/api/chat/queue", body, id);
    if (!reply) this.unanswered = { message: sameness(text, files), id };
    if (reply?.status === 200) {
      this.takeQueue(reply.body.queue);
      if (!this.state.run) await this.awaitDispatch();
    } else if (reply?.body.code === "already_sent") {
      await this.loadQueue();
    } else {
      this.undelivered(text, str(reply?.body.error), files);
    }
  }

  /** Once more with the same id when no answer arrives. */
  private async postAgain(path: string, body: Json, id: string): Promise<Reply> {
    let reply: Reply = null;
    for (let i = 0; i < POST_TRIES && !this.closed; i++) {
      reply = await this.wire.post(path, body, id);
      if (reply) break;
      await this.pause(RETRY_MS[i] ?? 1000);
    }
    return reply;
  }

  private undelivered(text: string, detail = "", files: Attachment[] = []): void {
    this.set({ notice: "notDelivered", detail });
    this.giveBack(text, files);
  }
  /** Texts that did not make it into the reply before it ended. */
  private returnAdded(delivered: string[] = []): void {
    const left = this.adding.filter((a) => !delivered.includes(a.text));
    this.adding = [];
    this.early.clear();
    this.showAdding();
    for (const a of left) this.undelivered(a.text);
  }
  private drop(entry: Adding): void {
    this.adding = this.adding.filter((a) => a !== entry);
    this.showAdding();
  }
  private showAdding(): void {
    this.set({ adding: this.adding.map((a) => a.text) });
  }
}
