/** Holds the to-dos of the computer: loads them, shows a change at once, sends one per workspace at a time and takes it
 *  back when the computer refuses. Also starts tasks for a to-do. */

import { taskFields, type Picked } from "./engine.ts";
import { Tray, type TrayWire } from "./files.ts";
import { obj, str, type Json } from "./model.ts";
import { Reloader } from "./reloader.ts";
import type { Reply } from "./results.ts";
import { inputsOf, TASK_FILES } from "./talk.ts";
import {
  changed,
  findTodo,
  handoffStamp,
  holds,
  parseTodo,
  parseTodos,
  putTodo,
  putVersion,
  todoKey,
  undoOf,
  type Change,
  type Link,
  type Todo,
  type TodoData,
} from "./todos.ts";

export interface TodoWire {
  load: () => Promise<TodoData | null>;
  /** `sendId`: the computer takes a request with the same id only once. */
  post: (path: string, body: Json, sendId?: string) => Promise<Reply>;
  newId: () => string;
  files: TrayWire;
  loadDismissed: () => Record<string, string>;
  saveDismissed: (entries: Record<string, string>) => void;
}

/** `starting`: the computer has the message, but the task is not there yet. `unanswered`: it may have happened. */
export type Problem =
  "changed" | "gone" | "unanswered" | "notAllowed" | "busy" | "queueFull" | "starting" | "failed";
export interface Failure {
  problem: Problem;
  /** The computer's own words. */
  detail: string;
}
export type Said =
  | "done"
  | "restored"
  | "snoozed"
  | "awake"
  | "due"
  | "added"
  | "moved";
/** One line about the last action, shown where it was done (`at`). */
export interface Notice {
  at: string;
  text: string;
  said: Said | null;
  failure: Failure | null;
  undo: (() => void) | null;
}
export interface NewTodo {
  domain: string;
  text: string;
  due: string | null;
}
export interface TodoState {
  /** With the changes that are still on their way. */
  data: TodoData | null;
  failed: boolean;
  notice: Notice | null;
  /** To-dos whose message to Zeno is on its way, by `todoKey`; `null` while it is, else why it did not work. */
  starts: Record<string, Failure | null>;
  /** The workspace the lists are limited to; `null` for all. */
  only: string | null;
  /** Finished turns moved back out of "Your turn" into normal to-dos, keyed by `todoKey` -> `handoffStamp`. */
  dismissed: Record<string, string>;
}
const EMPTY: TodoState = { data: null, failed: false, notice: null, starts: {}, only: null, dismissed: {} };

const failure = (problem: Problem, detail = ""): Failure => ({ problem, detail });
function refusal(reply: Reply): Failure {
  if (!reply) return failure("unanswered");
  const { status, body } = reply;
  if (status === 401 || status === 403) return failure("notAllowed");
  if (status === 404) return failure("gone");
  if (status === 429 || status === 503) return failure("busy");
  if (body.code === "queue_full") return failure("queueFull");
  return failure("failed", str(body.error).trim());
}
const accepted = (reply: Reply): boolean => reply?.status === 200 && reply.body.ok === true;
const isRepeat = (reply: Reply): boolean => reply?.status === 409 && reply.body.code === "already_sent";

const idKey = (path: string, body: Json): string => path + JSON.stringify(body);

interface Pending {
  todo: Pick<Todo, "domain" | "id">;
  change: Change;
}

export class TodoStore {
  state: TodoState = EMPTY;
  private base: TodoData | null = null;
  private pending: Pending[] = [];
  private readonly lines = new Map<string, Promise<unknown>>();
  private readonly listeners = new Set<() => void>();
  private readonly wire: TodoWire;
  private readonly loader: Reloader<TodoData>;
  /** Changes with `reset`; answers from before it are dropped. */
  private life = 0;
  /** The id of what got no answer yet, by what was sent: trying the same again must not do it twice. */
  private readonly ids = new Map<string, string>();
  /** What was typed for Zeno and not sent yet, by `todoKey`. */
  readonly unsent = new Map<string, string>();
  /** The model chosen for it, by `todoKey`. */
  readonly picked = new Map<string, Picked>();
  private readonly trays = new Map<string, Tray>();

  constructor(wire: TodoWire) {
    this.wire = wire;
    const saved = wire.loadDismissed();
    if (Object.keys(saved).length > 0) this.state = { ...EMPTY, dismissed: saved };
    this.loader = new Reloader(wire.load, (data) => {
      if (data) this.base = data;
      this.set({ failed: !data });
    });
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };
  readonly current = (): TodoState => this.state;
  readonly reload = (): Promise<boolean> => this.loader.reload();

  /** Forgets everything, for another computer. */
  reset(): void {
    this.life++;
    this.loader.invalidate();
    this.base = null;
    this.pending = [];
    this.lines.clear();
    this.ids.clear();
    this.unsent.clear();
    this.picked.clear();
    this.trays.clear();
    this.wire.saveDismissed({});
    this.state = EMPTY;
    this.tell();
  }

  showOnly(only: string | null): void {
    this.set({ only });
  }

  dismiss(notice: Notice): void {
    if (this.state.notice === notice) this.set({ notice: null });
  }

  /** Moves a finished/failed agent turn out of "Your turn" back to the regular list, with undo. */
  moveToTodos(todo: Todo, link: Link, at: string): void {
    const key = todoKey(todo);
    const stamp = handoffStamp(link);
    const prev = this.state.dismissed[key];
    const undo = () => {
      const next = { ...this.state.dismissed };
      if (prev === undefined) delete next[key];
      else next[key] = prev;
      this.wire.saveDismissed(next);
      this.set({ dismissed: next, notice: null });
    };
    this.putAside(key, stamp);
    this.set({
      notice: { at, text: todo.shownText, said: "moved", failure: null, undo },
    });
  }

  /** Remembers that this state of `key` was dealt with, also after a restart. */
  putAside(key: string, stamp: string): void {
    if (this.state.dismissed[key] === stamp) return;
    const next = { ...this.state.dismissed, [key]: stamp };
    this.wire.saveDismissed(next);
    this.set({ dismissed: next });
  }

  /** `at`: where to say how it went. `said`: nothing to say when it is null and it worked. */
  async change(todo: Todo, change: Change, at: string, said: Said | null): Promise<boolean> {
    const life = this.life;
    const pending: Pending = { todo, change };
    const back = undoOf(todo, change);
    const undo = () => void this.change(changed(todo, change), back, at, null);
    this.pending.push(pending);
    this.set({ notice: said && { at, text: todo.shownText, said, failure: null, undo } });
    const failed = await this.inLine(todo.domain, async () => {
      if (life !== this.life) return null;
      const result = await this.write(todo, change, true, life);
      if (life !== this.life) return null;
      // Only a load that began after the write knows how it ended.
      this.loader.invalidate();
      const landed = result?.problem === "unanswered" && (await this.reload()) && this.isAs(todo, change);
      this.pending = this.pending.filter((p) => p !== pending);
      return landed ? null : result;
    });
    if (life !== this.life) return false;
    if (failed) this.set({ notice: { at, text: todo.shownText, said: null, failure: failed, undo: null } });
    else this.set({});
    if (failed?.problem !== "unanswered") void this.reload();
    return !failed;
  }

  /** `null` when it was added. */
  async add(todo: NewTodo, at: string): Promise<Failure | null> {
    const life = this.life;
    const body = { domain: todo.domain, section: "triage", priority: "P1", text: todo.text, due: todo.due };
    const path = "/api/todos/add";
    const reply = await this.once(path, body);
    if (life !== this.life) return null;
    this.loader.invalidate();
    void this.reload();
    if (!accepted(reply) && !isRepeat(reply)) return refusal(reply);
    this.ids.delete(idKey(path, body));
    const stored = reply && parseTodo(reply.body.todo, todo.domain);
    if (this.base && stored) this.base = putTodo(this.base, stored);
    this.adopt(todo.domain, reply);
    this.set({ notice: { at, text: todo.text, said: "added", failure: null, undo: null } });
    return null;
  }

  /** The files that go to Zeno with it, by `todoKey`. */
  trayOf(key: string): Tray {
    const tray = this.trays.get(key) ?? new Tray(TASK_FILES, this.wire.files);
    this.trays.set(key, tray);
    return tray;
  }

  /** Gives a to-do to Zeno, with a message and its files or an action of its card. Returns the task to open, or `null`; `starts` says why. */
  async start(todo: Todo, what: string | { cardAction: string }): Promise<{ id: string; card: Json | null } | null> {
    const key = todoKey(todo);
    if (this.state.starts[key] === null) return null;
    const life = this.life;
    const before = this.taskOf(key);
    this.setStart(key, null);
    const typed = typeof what === "string";
    const tray = this.trayOf(key);
    const files = typed ? tray.files : [];
    const said = typed ? { message: what, ...inputsOf(files) } : { card_action: what.cardAction };
    const body = { domain: todo.domain, todo_id: todo.id, ...said, ...taskFields(this.picked.get(key), false) };
    const path = "/api/sessions/send";
    const reply = await this.once(path, body);
    if (life !== this.life) return null;
    const card = reply && obj(reply.body.proposal);
    let id = accepted(reply) ? str(card?.id) : "";
    this.loader.invalidate();
    const loaded = this.reload();
    const mayRun = !reply || accepted(reply) || isRepeat(reply);
    if (!id && mayRun) {
      await loaded;
      if (life !== this.life) return null;
      const now = this.taskOf(key);
      if (now !== before || accepted(reply)) id = now;
    }
    if (id || accepted(reply)) {
      if (typed) this.unsent.delete(key);
      tray.drop(files);
      this.picked.delete(key);
    }
    if (id) {
      this.ids.delete(idKey(path, body));
      this.clearStart(key);
      return { id, card: accepted(reply) ? card : null };
    }
    this.setStart(key, reply && mayRun ? failure("starting") : refusal(reply));
    return null;
  }
  clearStart(key: string): void {
    if (!(key in this.state.starts)) return;
    this.set({ starts: Object.fromEntries(Object.entries(this.state.starts).filter(([k]) => k !== key)) });
  }

  private taskOf(key: string): string {
    return this.base?.links[key]?.taskId ?? "";
  }
  private setStart(key: string, value: Failure | null): void {
    this.set({ starts: { ...this.state.starts, [key]: value } });
  }

  /** The same content keeps its id until it is known how it ended. */
  private async once(path: string, body: Json): Promise<Reply> {
    const life = this.life;
    const what = idKey(path, body);
    const id = this.ids.get(what) ?? this.wire.newId();
    this.ids.set(what, id);
    const reply = await this.wire.post(path, body, id);
    if (reply && !isRepeat(reply) && life === this.life) this.ids.delete(what);
    return reply;
  }

  /** One at a time in each workspace: every write changes the version the next one has to name. */
  private inLine<T>(domain: string, run: () => Promise<T>): Promise<T> {
    const next = (this.lines.get(domain) ?? Promise.resolve()).then(run, run);
    this.lines.set(domain, next);
    return next;
  }

  private async write(todo: Todo, change: Change, again: boolean, life: number): Promise<Failure | null> {
    const { domain, id } = todo;
    const version = this.base?.versions[domain] || todo.version;
    const reply = await this.wire.post("/api/todos/update", { domain, id, version, ...change });
    if (life !== this.life) return null;
    if (accepted(reply)) {
      const stored = reply && parseTodo(reply.body.todo, domain);
      if (this.base && stored) this.base = putTodo(this.base, stored);
      this.adopt(domain, reply);
      return null;
    }
    if (reply?.status !== 409 || reply.body.code !== "conflict") return refusal(reply);
    if (this.base && Array.isArray(reply.body.todos)) {
      const items = parseTodos(reply.body.todos, domain);
      this.base = { ...this.base, todos: { ...this.base.todos, [domain]: items } };
    }
    this.adopt(domain, reply);
    const now = this.base && findTodo(this.base, todo);
    if (!now) return failure("gone");
    if (now.text !== todo.text || !again || !str(reply.body.version)) return failure("changed");
    return this.write({ ...now, version: str(reply.body.version) }, change, false, life);
  }
  private adopt(domain: string, reply: Reply): void {
    if (this.base) this.base = putVersion(this.base, domain, str(reply?.body.version));
  }
  private isAs(todo: Todo, change: Change): boolean {
    const now = this.base && findTodo(this.base, todo);
    return now !== null && holds(now, change);
  }

  private set(change: Partial<TodoState>): void {
    const data =
      this.base &&
      this.pending.reduce((d, p) => {
        const todo = findTodo(d, p.todo);
        return todo ? putTodo(d, changed(todo, p.change)) : d;
      }, this.base);
    this.state = { ...this.state, ...change, data };
    this.tell();
  }
  private tell(): void {
    this.listeners.forEach((l) => l());
  }
}
