/** The to-do lists as the computer sends them, their groups and order (the same as in the console), and changes to them. */

import { list, obj, str, type Json } from "./model.ts";
import { dayOf, daysUntil, moment, startOf, addDays, wall } from "./todoTime.ts";

export interface Todo {
  id: string;
  domain: string;
  version: string;
  line: number;
  section: string;
  done: boolean;
  rejected: boolean;
  priority: string;
  isNew: boolean;
  text: string;
  /** Without its tags, which are shown next to it. */
  shownText: string;
  tags: string[];
  due: string | null;
  dueHasTime: boolean;
  overdue: boolean;
  snooze: string | null;
  snoozed: boolean;
  sourceIds: string[];
  details: string[];
}
/** The task Zeno works on a to-do with. */
export interface Link {
  taskId: string;
  status: string;
  session: string;
  finishedAt: number;
  openDraftCount?: number;
}
export interface MergeCommit {
  repo: string;
  sha: string;
  subject: string;
  target: string;
  merged: boolean;
  mergedAt: string;
  squash: boolean;
  mergeSubject: string;
}
export interface MergeHint {
  target: string;
  allMerged: boolean;
  mergedCount: number;
  totalCount: number;
  unresolved: number;
  commits: MergeCommit[];
}
export interface TodoData {
  todos: Record<string, Todo[]>;
  versions: Record<string, string>;
  /** By `todoKey`. */
  links: Record<string, Link>;
  /** By `todoKey`. */
  mergeHints?: Record<string, MergeHint>;
}
export const todoKey = (t: Pick<Todo, "domain" | "id">): string => `${t.domain}:${t.id}`;

const strings = (v: unknown): string[] => list(v).map(str).filter(Boolean);
export function parseTodo(raw: unknown, domain: string): Todo | null {
  const t = obj(raw);
  const id = str(t.id);
  const text = str(t.text);
  if (!id) return null;
  const details = strings(t.details);
  return {
    id,
    domain,
    version: str(t.version),
    line: typeof t.line === "number" ? t.line : 0,
    section: str(t.section_key),
    done: t.done === true,
    rejected: t.rejected === true,
    priority: str(t.priority),
    isNew: t.is_new === true,
    text,
    shownText: str(t.text_untagged) || text,
    tags: strings(t.tags),
    due: str(t.due) || null,
    dueHasTime: t.due_has_time === true,
    overdue: t.overdue === true,
    snooze: str(t.snooze) || null,
    snoozed: t.snoozed === true,
    sourceIds: strings(t.source_ids),
    details: details.length ? details : strings(t.children),
  };
}
export const parseTodos = (raw: unknown, domain: string): Todo[] =>
  list(raw).flatMap((t) => parseTodo(t, domain) ?? []);

function parseMergeHint(raw: unknown): MergeHint | null {
  const h = obj(raw);
  const commits = list(h.commits)
    .map(obj)
    .filter((c) => str(c.sha) || str(c.subject))
    .map((c) => ({
      repo: str(c.repo),
      sha: str(c.sha),
      subject: str(c.subject),
      target: str(c.target),
      merged: c.merged === true,
      mergedAt: str(c.merged_at),
      squash: c.squash === true,
      mergeSubject: str(c.merge_subject),
    }));
  if (!commits.length && !(typeof h.unresolved === "number" && h.unresolved > 0)) return null;
  const totalCount = typeof h.total_count === "number" ? h.total_count : commits.length;
  const mergedCount = typeof h.merged_count === "number" ? h.merged_count : commits.filter((c) => c.merged).length;
  return {
    target: str(h.target) || "main",
    allMerged: h.all_merged === true,
    mergedCount,
    totalCount,
    unresolved: typeof h.unresolved === "number" ? h.unresolved : 0,
    commits,
  };
}

/** `null` when the answer holds no lists at all: that must not read as "nothing to do". */
export function parseTodoData(body: Json): TodoData | null {
  if (!body.todos || typeof body.todos !== "object" || Array.isArray(body.todos)) return null;
  const links: Record<string, Link> = {};
  for (const [domain, byId] of Object.entries(obj(body.todo_workbenches))) {
    for (const [id, raw] of Object.entries(obj(byId))) {
      const w = obj(raw);
      const openDraftCount = typeof w.open_draft_count === "number" && w.open_draft_count > 0 ? w.open_draft_count : 0;
      if (!str(w.proposal_id) && !openDraftCount) continue;
      links[todoKey({ domain, id })] = {
        taskId: str(w.proposal_id),
        status: str(w.proposal_status),
        session: str(w.session_status).toLowerCase(),
        finishedAt: moment(str(w.finished_at)) ?? 0,
        ...(openDraftCount ? { openDraftCount } : {}),
      };
    }
  }
  const mergeHints: Record<string, MergeHint> = {};
  for (const [domain, byId] of Object.entries(obj(body.merge_hints))) {
    for (const [id, raw] of Object.entries(obj(byId))) {
      const hint = parseMergeHint(raw);
      if (hint) mergeHints[todoKey({ domain, id })] = hint;
    }
  }
  return {
    todos: Object.fromEntries(Object.entries(body.todos).map(([d, items]) => [d, parseTodos(items, d)])),
    versions: Object.fromEntries(Object.entries(obj(body.todo_versions)).map(([d, v]) => [d, str(v)])),
    links,
    ...(Object.keys(mergeHints).length ? { mergeHints } : {}),
  };
}
/** The same lists with the to-dos of one workspace. */
export const inWorkspace = (data: TodoData, domain: string | null): TodoData =>
  domain === null ? data : { ...data, todos: { [domain]: data.todos[domain] ?? [] } };
export const allTodos = (data: TodoData): Todo[] => Object.values(data.todos).flat();
export const findTodo = (data: TodoData, key: Pick<Todo, "domain" | "id">): Todo | null =>
  data.todos[key.domain]?.find((t) => t.id === key.id) ?? null;

export type DueState = "overdue" | "today" | "soon" | "later";
/** A to-do for a day is overdue when that day is over. */
export function dueState(t: Todo, now: number): DueState | null {
  const day = wall(t.due)?.day;
  if (!day) return t.overdue && !t.done ? "overdue" : null;
  const deadline = t.dueHasTime ? moment(t.due) : startOf(addDays(day, 1));
  if (t.overdue || (deadline ?? 0) <= now) return "overdue";
  if (daysUntil(day, now) === 0) return "today";
  return (deadline ?? 0) - now <= 86_400_000 ? "soon" : "later";
}
export function isSnoozed(t: Todo, now: number): boolean {
  if (t.done) return false;
  const until = moment(t.snooze);
  return until === null ? t.snoozed : until > now;
}

const BUSY = new Set(["running", "working", "in_progress", "executing", "queued", "pending", "waiting", "starting"]);
export type Phase = "running" | "finished" | null;
/** Identifies a finished turn so dismissing it stays local until a newer turn finishes. */
export const handoffStamp = (link: Link): string =>
  `${link.taskId}:${link.finishedAt || link.session || link.status}`;
export function phaseOf(
  t: Todo,
  link: Link | undefined,
  dismissed?: Readonly<Record<string, string>>,
): Phase {
  if (t.done || !link) return null;
  if (BUSY.has(link.session) || link.status === "executing") return "running";
  if (dismissed && dismissed[todoKey(t)] === handoffStamp(link)) return null;
  if (hasFailed(link)) return "finished";
  return link.session === "completed" && link.finishedAt > 0 ? "finished" : null;
}
export const hasFailed = (link: Link): boolean =>
  link.session === "failed" || link.session === "error" || link.status === "failed";
/** The task ended before it had a session, so there is nothing to talk to: the next message starts a new one. */
export const isOver = (link: Link): boolean => ["failed", "rejected", "expired"].includes(link.status);

const rank = (order: string[], value: string) => {
  const at = order.indexOf(value);
  return at < 0 ? order.length : at;
};
const priorityOf = (t: Todo) => rank(["P0", "P1", "P2", "P3"], t.priority);
const sectionOf = (t: Todo) => rank(["active", "triage", "later"], t.section);
function dueRank(t: Todo, now: number): number {
  const state = dueState(t, now);
  if (state === "overdue") return 0;
  return state === "today" ? 1 : 2;
}
function urgency(t: Todo, now: number): number {
  const due = dueRank(t, now);
  if (due === 0) return 0;
  if (t.priority === "P0") return 1;
  if (t.priority === "P1") return 2;
  return due === 1 ? 3 : 4;
}
const compareOpen = (a: Todo, b: Todo, now: number): number =>
  urgency(a, now) - urgency(b, now) ||
  priorityOf(a) - priorityOf(b) ||
  dueRank(a, now) - dueRank(b, now) ||
  sectionOf(a) - sectionOf(b) ||
  a.line - b.line;

export interface Groups {
  handoff: Todo[];
  running: Todo[];
  open: Todo[];
  snoozed: Todo[];
  done: Todo[];
}
/** To-dos on which a turn of Zeno ended, newest first. */
export function handoffsOf(data: TodoData, now: number, dismissed?: Readonly<Record<string, string>>): Todo[] {
  const linkOf = (t: Todo) => data.links[todoKey(t)];
  return allTodos(data)
    .filter((t) => !t.rejected && phaseOf(t, linkOf(t), dismissed) === "finished" && !isSnoozed(t, now))
    .sort((a, b) => (linkOf(b)?.finishedAt ?? 0) - (linkOf(a)?.finishedAt ?? 0) || compareOpen(a, b, now));
}
/** Every to-do is in exactly one group. */
export function groupsOf(
  data: TodoData,
  now: number,
  dismissed?: Readonly<Record<string, string>>,
): Groups {
  const all = allTodos(data);
  const linkOf = (t: Todo) => data.links[todoKey(t)];
  const live = all.filter((t) => !t.done && !t.rejected).sort((a, b) => compareOpen(a, b, now));
  const snoozed = live.filter((t) => isSnoozed(t, now));
  const open = live.filter((t) => !isSnoozed(t, now));
  const inPhase = (phase: Phase) => open.filter((t) => phaseOf(t, linkOf(t), dismissed) === phase);
  const today = dayOf(new Date(now)).slice(5);
  const isToday = (t: Todo) => [t.text, ...t.details].some((l) => l.includes(today));
  return {
    handoff: handoffsOf(data, now, dismissed),
    running: inPhase("running"),
    open: inPhase(null),
    snoozed: snoozed.sort((a, b) => (moment(a.snooze) ?? 0) - (moment(b.snooze) ?? 0)),
    done: all
      .filter((t) => t.done || t.rejected)
      .sort((a, b) => Number(isToday(b)) - Number(isToday(a)) || a.line - b.line),
  };
}

/** What there is to do now, without what was put off. */
export const liveCount = (g: Groups): number => g.handoff.length + g.running.length + g.open.length;

export type TodoSegment = "open" | "snoozed" | "done";

/** First to-do for the wide split-view detail pane under the active segment and workspace filter. */
export function defaultTodoTarget(
  data: TodoData,
  segment: TodoSegment,
  only: string | null,
  now: number,
  dismissed?: Readonly<Record<string, string>>,
): { kind: "todo"; id: string; domain: string } | null {
  const g = groupsOf(inWorkspace(data, only), now, dismissed);
  const first =
    segment === "open"
      ? (g.handoff[0] ?? g.running[0] ?? g.open[0])
      : segment === "snoozed"
        ? g.snoozed[0]
        : g.done[0];
  return first ? { kind: "todo", id: first.id, domain: first.domain } : null;
}

/** O(N) open count for one workspace (matches `liveCount(groupsOf(inWorkspace(data, domain), now))`). */
export function countWorkspaceLive(data: TodoData, domain: string, now: number): number {
  let n = 0;
  for (const t of data.todos[domain] ?? []) {
    if (!t.done && !t.rejected && !isSnoozed(t, now)) n++;
  }
  return n;
}

/** What `/api/todos/update` takes. Always the wanted state, never "the other one", so doing it twice does no harm. */
export interface Change {
  done?: boolean;
  rejected?: boolean;
  due?: string | null;
  snooze?: string | null;
}
export const isClosed = (t: Todo): boolean => t.done || t.rejected;
export const COMPLETE: Change = { done: true };
export const RESTORE: Change = { done: false, rejected: false };

/** The to-do as it will be. */
export function changed(t: Todo, change: Change): Todo {
  const next = { ...t };
  if (change.done !== undefined) next.done = change.done;
  if (change.rejected !== undefined) next.rejected = change.rejected;
  if (next.rejected) next.done = true;
  if (change.due !== undefined) {
    next.due = change.due;
    next.dueHasTime = Boolean(wall(change.due)?.time);
    next.overdue = false;
  }
  if (change.snooze !== undefined) {
    next.snooze = change.snooze;
    next.snoozed = false;
  }
  return next;
}

/** A stored time the way it is written back. */
function written(value: string | null, hasTime: boolean): string | null {
  const w = wall(value);
  if (!w) return null;
  return hasTime && w.time ? `${w.day}T${w.time}` : w.day;
}
/** The change that takes `change` back. */
export function undoOf(t: Todo, change: Change): Change {
  const back: Change = {};
  if (change.done !== undefined) back.done = t.done;
  if (t.rejected && change.done !== undefined) back.rejected = true;
  if (change.due !== undefined) back.due = written(t.due, t.dueHasTime);
  if (change.snooze !== undefined) back.snooze = written(t.snooze, true);
  return back;
}
/** Whether the to-do is already as `change` wants it. */
export function holds(t: Todo, change: Change): boolean {
  return (
    (change.done === undefined || t.done === change.done) &&
    (change.rejected === undefined || t.rejected === change.rejected) &&
    (change.due === undefined || written(t.due, t.dueHasTime) === change.due) &&
    (change.snooze === undefined || written(t.snooze, true) === change.snooze)
  );
}

export const putTodo = (data: TodoData, todo: Todo): TodoData => {
  const items = data.todos[todo.domain] ?? [];
  const known = items.some((t) => t.id === todo.id);
  const next = known ? items.map((t) => (t.id === todo.id ? todo : t)) : [...items, todo];
  return { ...data, todos: { ...data.todos, [todo.domain]: next } };
};
export const putVersion = (data: TodoData, domain: string, version: string): TodoData =>
  version ? { ...data, versions: { ...data.versions, [domain]: version } } : data;

/** One message inside an original-message context thread. */
export interface ContextMessage {
  sender: string;
  senderEmail: string;
  subject: string;
  at: string;
  text: string;
  mine: boolean;
}
/** The original message and its surrounding context, for reading next to the to-do. */
export interface Source {
  channel: string;
  sender: string;
  senderEmail: string;
  subject: string;
  chat: string;
  at: string;
  text: string;
  mine: boolean;
  before: ContextMessage[];
  after: ContextMessage[];
}
const parseContextMessage = (raw: unknown): ContextMessage | null => {
  const m = obj(raw);
  const text = str(m.content).trim();
  if (!text) return null;
  return {
    sender: str(m.sender),
    senderEmail: str(m.sender_email),
    subject: str(m.subject),
    at: str(m.timestamp),
    text,
    mine: m.direction === "out",
  };
};
export function parseSource(body: Json): Source | null {
  const m = obj(body.message);
  const text = str(m.content).trim();
  if (!text) return null;
  return {
    channel: str(body.channel) || str(m.channel),
    sender: str(m.sender),
    senderEmail: str(m.sender_email),
    subject: str(m.subject),
    chat: str(m.chat_name),
    at: str(m.timestamp),
    text,
    mine: m.direction === "out",
    before: list(body.before).flatMap((x) => parseContextMessage(x) ?? []),
    after: list(body.after).flatMap((x) => parseContextMessage(x) ?? []),
  };
}
export const sourceId = (t: Todo): string | null =>
  t.sourceIds.find((id) => /^(wx[34]:|om_|mail:|slack:|wecom:|dingtalk:|dt:)/.test(id)) ?? null;
