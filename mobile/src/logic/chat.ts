/** The chat with Zeno: stored messages, the reply being written, and the topics. Read defensively, like `model.ts`. */

import { parseChildren, type Child } from "./children.ts";
import { list, obj, parseCards, str, type Card, type Json } from "./model.ts";
import { parsePref, type Choice } from "./engine.ts";
import { parseOutboxDrafts, type OutboxDraft } from "./drafts.ts";
import { parseAttachments, parseInputs, type Attachment } from "./files.ts";
import { parseImages, type StoredImage } from "./replyImages.ts";
import { parseHelpers, type Helper } from "./spawns.ts";
import {
  canonicalTool,
  extractPlan,
  hasArgs,
  inOrder,
  stepDetail,
  summarizeThought,
  type Step,
  type StepState,
} from "./trace.ts";

export const MAIN = "main";
/** Longer texts can't be added to a running reply; they wait in line instead. */
export const STEER_MAX = 2000;

export type { Step, StepState };
/** A tool approval asked for during the reply. */
export interface Ask {
  id: string;
  tool: string;
  open: boolean;
}
/** What the owner added while the reply was being written. `at`: how many characters it had by then. */
export interface Added {
  text: string;
  at: number;
}
export type MessageState = "running" | "done" | "failed" | "stopped";
export interface Message {
  key: string;
  /** `report`: helper tasks reported back, and Zeno answers that. */
  role: "user" | "assistant" | "report" | "event";
  text: string;
  at: number;
  files: Attachment[];
  /** Pictures on the computer that the text refers to. */
  images: StoredImage[];
  steps: Step[];
  /** Of chats from before topics took the place of cards; they are only read. */
  cards: Card[];
  drafts: OutboxDraft[];
  helpers: Helper[];
  runId?: string;
  /** The owner's side, but written by Zeno in the chat. */
  relayed?: boolean;
  /** The task an `event` is about. */
  about: string | null;
  asks: Ask[];
  added: Added[];
  state: MessageState;
  error: string;
}
export interface QueueItem {
  id: string;
  text: string;
  files: Attachment[];
  /** On its way into the running reply; cannot be edited or removed. */
  steering: boolean;
}
export interface Queue {
  items: QueueItem[];
  paused: boolean;
  reason: string;
}
export interface Session {
  id: string;
  domain: string;
  title: string;
  messages: Message[];
  /** How many records moved to the archive. Keys go on counting from there, so a message keeps its own. */
  archived: number;
  /** How many the stored chat has, the hidden ones included. */
  records: number;
  /** The model this chat stays with; `null` follows the default. */
  engine: Choice | null;
}
export interface Crew {
  id: string;
  name: string;
  /** The look of the lead; empty: one that goes with the id. */
  logo: string;
  /** Null from a computer that does not tell them. */
  members: { id: string; name: string; logo: string; childId: string | null }[] | null;
}
export interface Topic {
  id: string;
  title: string;
  domain: string;
  pinned: boolean;
  updatedAt: number;
  /** Last activity timestamp (`active_at`, falling back to `updated_at`). */
  activeAt: number;
  running: boolean;
  pendingPermission: boolean;
  pendingQuestion: boolean;
  needsOwner: boolean;
  queueCount: number;
  /** The topics Zeno opened from this one, in that order. */
  children: Child[];
  /** Set when this is the chat of a crew's lead. */
  crew: Crew | null;
}

const time = (v: unknown): number => {
  const t = Date.parse(str(v));
  return Number.isNaN(t) ? 0 : t;
};
const count = (v: unknown): number => (typeof v === "number" && v > 0 ? Math.floor(v) : 0);

export const newSessionId = (random: () => number = Math.random): string =>
  `s_${Array.from({ length: 12 }, () => Math.floor(random() * 16).toString(16)).join("")}`;

export function message(role: Message["role"], text: string, patch: Partial<Message> = {}): Message {
  return {
    key: "",
    role,
    text,
    at: 0,
    files: [],
    images: [],
    steps: [],
    cards: [],
    drafts: [],
    helpers: [],
    about: null,
    asks: [],
    added: [],
    state: "done",
    error: "",
    ...patch,
  };
}

const STEP_STATES: Record<string, StepState> = { running: "running", error: "failed", interrupted: "stopped", pending: "stopped" };
const num = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);
const parseStep = (raw: Json, index: number): Step => {
  const rawName = str(raw.name);
  const args = obj(raw.arguments);
  const output = str(raw.summary).trim();
  const durationMs = num(raw.duration_ms);
  const at = str(raw.at).trim();
  const order = num(raw.order);
  const plan = extractPlan(rawName, args);
  const step: Step = {
    id: str(raw.id) || `${rawName}-${index}`,
    tool: canonicalTool(rawName),
    detail: stepDetail(rawName, args),
    state: STEP_STATES[str(raw.status)] ?? "ok",
  };
  if (hasArgs(args)) step.args = args;
  if (output) step.output = output;
  if (durationMs !== undefined) step.durationMs = durationMs;
  if (at) step.at = at;
  if (order !== undefined) step.order = order;
  if (plan) step.plan = plan;
  return step;
};
const parseThought = (raw: Json, index: number): Step | null => {
  const text = str(raw.text).trim();
  if (!text) return null;
  const order = num(raw.order);
  const step: Step = {
    id: str(raw.id) ? `thought:${str(raw.id)}` : `thought:${index}`,
    kind: "thinking",
    tool: "thinking",
    detail: summarizeThought(text, ""),
    state: "ok",
    output: text,
  };
  if (order !== undefined) step.order = order;
  return step;
};
/** A group is shown as its tasks. */
const parseGroupCards = (raw: unknown): Card[] =>
  list(raw)
    .map(obj)
    .flatMap((g) => parseCards([...list(g.children), g.review]));

const STOPPED = "（已中止生成）";
const FAILED = "⚠️ 本轮未完成：";
/** The computer writes how a reply ended into its text; the app shows that in its own words. */
function withoutEnding(text: string, state: MessageState): string {
  if (state === "stopped" && text.endsWith(STOPPED)) return text.slice(0, -STOPPED.length).trimEnd();
  const at = state === "failed" ? text.lastIndexOf(FAILED) : -1;
  return at < 0 ? text : text.slice(0, at).trimEnd();
}

const ROLES: Record<string, Message["role"]> = {
  user: "user",
  assistant: "assistant",
  subagent_report: "report",
  system_event: "event",
};
function parseMessage(raw: Json, key: string): Message | null {
  const role = ROLES[str(raw.role)];
  if (!role) return null;
  let state: MessageState = "done";
  if (str(raw.error)) state = "failed";
  else if (raw.cancelled === true) state = "stopped";
  const tools = list(raw.tool_calls).map(obj).map(parseStep);
  const thoughts = list(raw.thoughts).map(obj).map(parseThought).filter((x): x is Step => x !== null);
  const runId = str(raw.run_id);
  return message(role, withoutEnding(str(raw.content), state), {
    key,
    at: time(raw.at),
    files: parseAttachments(raw.attachments),
    images: parseImages(raw.images),
    steps: inOrder([...thoughts, ...tools]),
    cards: [...parseCards(raw.proposals), ...parseGroupCards(raw.task_groups)],
    drafts: parseOutboxDrafts(raw.drafts),
    helpers: parseHelpers(raw.spawns),
    ...(runId ? { runId } : {}),
    about: str(raw.event_kind) === "session_finished" ? str(raw.event_ref) || null : null,
    state,
    error: str(raw.error),
  });
}

/** Reminders and triage notes are kept in the main chat but the console never shows them there either. */
const isHidden = (raw: Json): boolean =>
  str(raw.role) === "system_event" && ["reminder", "triage"].includes(str(raw.event_kind));

function parseMessages(records: unknown, keyOf: (index: number) => string): Message[] {
  const messages: Message[] = [];
  /** Added while the reply that follows was written. */
  let added: { shown: Message; at: number }[] = [];
  const flush = () => {
    messages.push(...added.map((a) => a.shown));
    added = [];
  };
  list(records)
    .map(obj)
    .forEach((record, index) => {
      if (isHidden(record)) return;
      const shown = parseMessage(record, keyOf(index));
      if (!shown) return;
      if (shown.role === "user" && record.steer === true) {
        added.push({ shown, at: count(record.steer_at) });
        return;
      }
      if (shown.role === "assistant") {
        shown.added = added.map((a) => ({ text: a.shown.text, at: a.at }));
        added = [];
      }
      flush();
      messages.push(shown);
    });
  flush();
  return messages;
}

export function parseSession(raw: unknown): Session | null {
  const s = obj(raw);
  const id = str(s.id);
  if (!id) return null;
  const archived = count(s.archived_count);
  const messages = parseMessages(s.messages, (i) => `m${archived + i}`);
  return {
    id,
    domain: str(s.domain) || "all",
    title: str(s.title),
    messages,
    archived,
    records: list(s.messages).length,
    engine: parsePref(s.engine_pref),
  };
}

const placeOf = (m: Message): number => (/^m\d+$/.test(m.key) ? Number(m.key.slice(1)) : -1);
/** What the stored chat no longer has because it moved to the archive. Null when more is missing in between. */
export function movedOut(before: Session, now: Session): Message[] | null {
  // Every record counts, also those that are not shown.
  if (now.archived > before.archived + before.records) return null;
  return before.messages.filter((m) => placeOf(m) < now.archived);
}

export interface Page {
  messages: Message[];
  /** Where the next older page ends; null at the beginning of the chat. */
  before: string | null;
}
/** A page of the archive. `known`: what is shown already; pages may repeat some of it. `number`: a different one for each page. */
export function parsePage(raw: unknown, known: Message[], number: number): Page {
  const body = obj(raw);
  const idOf = (m: Message) => `${m.role}|${m.at}|${m.text}`;
  const seen = new Set(known.map(idOf));
  const messages = parseMessages(body.messages, (i) => `p${number}.${i}`).filter((m) => !seen.has(idOf(m)));
  return { messages, before: str(body.next_before) || null };
}

function parseCrew(raw: unknown): Crew | null {
  const c = obj(raw);
  const named = (x: Json) => ({ id: str(x.id), name: str(x.name).trim(), logo: str(x.logo) });
  const members = list(c.members)
    .map(obj)
    .filter((m) => str(m.id))
    .map((m) => ({ ...named(m), childId: str(m.child_id) || null }));
  return str(c.id) ? { ...named(c), members: Array.isArray(c.members) ? members : null } : null;
}
export function parseTopics(raw: unknown): Topic[] {
  return list(raw)
    .map(obj)
    .filter((s) => str(s.id))
    .map((s) => {
      const id = str(s.id);
      const updatedAt = time(s.updated_at);
      const activeAt = time(s.active_at) || updatedAt;
      const pendingPermission = s.pending_permission === true;
      const pendingQuestion = s.pending_question === true;
      return {
        id,
        title: str(s.title).trim(),
        domain: str(s.domain) || "all",
        pinned: s.pinned === true,
        updatedAt,
        activeAt,
        running: s.running === true,
        pendingPermission,
        pendingQuestion,
        needsOwner: pendingPermission || pendingQuestion,
        queueCount: count(s.queue_count),
        children: parseChildren(s.children),
        crew: parseCrew(s.crew),
      };
    })
    .sort((a, b) => b.activeAt - a.activeAt);
}

/** The line of a chat has the files themselves, the one of a task names them beside its inputs. */
function queuedFiles(raw: Json): Attachment[] {
  if (raw.attachments) return parseAttachments(raw.attachments);
  const names = list(raw.attachment_names);
  // Files with the same name are named once.
  return parseInputs(raw.inputs, names.length === list(raw.inputs).length ? names : []);
}
export function parseQueue(raw: unknown): Queue {
  const q = obj(raw);
  return {
    items: list(q.items)
      .map(obj)
      .filter((i) => str(i.id))
      .map((i) => ({
        id: str(i.id),
        text: str(i.text),
        files: queuedFiles(i),
        steering: i.steering === true,
      })),
    paused: q.paused === true,
    reason: str(q.pause_reason),
  };
}

/** One reply from its start to its end, as far as the phone has heard of it. */
export interface Run {
  /** The computer's id; empty until it is known. */
  id: string;
  /** The last frame seen, for continuing after a break. */
  seq: number;
  user: Message;
  reply: Message;
  /** `ended`: heard to the end. `gone`: the computer no longer runs it, the stored chat has the result. */
  phase: "open" | "ended" | "gone";
  /** The owner's message is part of the stored chat. False: it has to be sent again. */
  kept: boolean;
  code: string;
}
export const newRun = (key: string, text: string, at: number, files: Attachment[] = []): Run => ({
  id: "",
  seq: 0,
  user: message("user", text, { key: `${key}:u`, at, files }),
  reply: message("assistant", "", { key: `${key}:a`, at, state: "running" }),
  phase: "open",
  kept: true,
  code: "",
});

/** Who asked, as the start of a run and `chat/active` tell it. */
function withUser(run: Run, raw: unknown): Run {
  const u = obj(raw);
  const role = str(u.role) === "subagent_report" ? "report" : "user";
  const text = str(u.text) || run.user.text;
  return { ...run, user: { ...run.user, role, text, files: parseAttachments(u.attachments) } };
}
/** A run found on the computer, to be followed from its first frame. */
export function foundRun(raw: unknown): Run | null {
  const r = obj(raw);
  const id = str(r.run_id);
  return id ? { ...withUser(newRun(id, "", time(r.started_at)), r.user), id } : null;
}

function put<T extends { id: string }>(items: T[], next: T[]): T[] {
  const out = [...items];
  for (const item of next) {
    const at = out.findIndex((x) => x.id === item.id);
    if (at < 0) out.push(item);
    else out[at] = item;
  }
  return out;
}

function withStep(steps: Step[], data: Json): Step[] {
  const next = parseStep(data, steps.length);
  if (str(data.status) !== "running") next.state = data.ok === false ? "failed" : "ok";
  const at = steps.findIndex((s) =>
    s.kind !== "thinking" && (str(data.id) ? s.id === next.id : s.tool === next.tool && s.state === "running"),
  );
  const known = steps[at];
  if (!known) return [...steps, next];
  const merged: Step = {
    ...known,
    state: next.state,
    tool: next.tool || known.tool,
    detail: next.detail || known.detail,
  };
  if (next.args) merged.args = next.args;
  if (next.output) merged.output = next.output;
  if (next.durationMs !== undefined) merged.durationMs = next.durationMs;
  if (next.at) merged.at = next.at;
  if (next.order !== undefined) merged.order = next.order;
  if (next.plan) merged.plan = next.plan;
  return steps.map((s, i) => (i === at ? merged : s));
}

function withThought(steps: Step[], data: Json): Step[] {
  const next = parseThought(data, steps.length);
  if (!next) return steps;
  const at = steps.findIndex((s) => s.id === next.id);
  if (at < 0) return [...steps, next];
  const prev = steps[at]!;
  const merged: Step = {
    ...prev,
    detail: next.detail || prev.detail,
    output: next.output || prev.output,
    ...(next.order !== undefined ? { order: next.order } : {}),
  };
  return steps.map((s, i) => (i === at ? merged : s));
}

/** Nothing keeps running once the reply has ended. */
const settled = (reply: Message, state: MessageState, error = ""): Message => ({
  ...reply,
  state,
  error,
  text: withoutEnding(reply.text, state),
  steps: reply.steps.map((s) => (s.state === "running" ? { ...s, state: state === "done" ? "ok" : "stopped" } : s)),
  asks: reply.asks.map((a) => ({ ...a, open: false })),
});

export function applyFrame(run: Run, event: string, raw: unknown, seq: number): Run {
  if (run.phase !== "open" || (seq > 0 && seq <= run.seq)) return run;
  const data = obj(raw);
  const at = { ...run, seq: Math.max(run.seq, seq) };
  const reply = (patch: Partial<Message>): Run => ({ ...at, reply: { ...at.reply, ...patch } });
  const r = at.reply;
  switch (event) {
    case "run_started": {
      const id = str(data.run_id) || at.id;
      const next = withUser(at, data.user);
      return { ...next, id, reply: id ? { ...next.reply, runId: id } : next.reply };
    }
    case "delta":
      return reply({ text: r.text + str(data.text) });
    case "tool":
      return reply({ steps: withStep(r.steps, data) });
    case "thinking":
      return reply({ steps: withThought(r.steps, data) });
    case "draft":
      return reply({ drafts: put(r.drafts, parseOutboxDrafts([data])) });
    case "spawn": {
      const runId = str(data.run_id) || r.runId;
      return reply({ helpers: put(r.helpers, parseHelpers([data])), ...(runId ? { runId } : {}) });
    }
    case "permission_request": {
      const id = str(data.request_id);
      return id ? reply({ asks: put(r.asks, [{ id, tool: str(data.tool), open: true }]) }) : at;
    }
    case "permission_resolved":
      return reply({ asks: r.asks.map((a) => (a.id === str(data.request_id) ? { ...a, open: false } : a)) });
    case "done": {
      const text = typeof data.full_text === "string" ? data.full_text : r.text;
      let steps = r.steps;
      for (const th of list(data.thoughts).map(obj)) steps = withThought(steps, th);
      const runId = str(data.run_id) || r.runId || at.id;
      const ended: Message = {
        ...r,
        text,
        images: parseImages(data.images),
        steps: inOrder(steps),
        ...(runId ? { runId } : {}),
        drafts: put(r.drafts, parseOutboxDrafts(data.drafts)),
        helpers: put(r.helpers, parseHelpers(data.spawns)),
        added: list(data.steers)
          .map(obj)
          .map((s) => ({ text: str(s.text), at: count(s.steer_at) })),
      };
      return { ...at, phase: "ended", reply: settled(ended, data.cancelled === true ? "stopped" : "done") };
    }
    case "error": {
      const code = str(data.code);
      if (code === "no_active_run") return { ...at, phase: "gone" };
      return {
        ...at,
        phase: "ended",
        kept: data.persisted === true,
        code,
        reply: settled({ ...r, images: parseImages(data.images) }, "failed", str(data.error).trim()),
      };
    }
    default:
      return at;
  }
}

/** Where the text may be cut near `at` characters: after a line, never inside a code block. */
function cutAt(text: string, at: number): number {
  let i = 0;
  for (let cp = 0; cp < at && i < text.length; cp++) {
    const code = text.charCodeAt(i);
    i += code >= 0xd800 && code <= 0xdbff && i + 1 < text.length && text.charCodeAt(i + 1) >= 0xdc00 && text.charCodeAt(i + 1) <= 0xdfff ? 2 : 1;
  }
  if (i > 0 && i < text.length && text[i - 1] !== "\n") {
    const end = text.indexOf("\n", i);
    i = end < 0 ? text.length : end + 1;
  }
  const isFence = (line: string) => line.trimStart().startsWith("```");
  if (text.slice(0, i).split("\n").filter(isFence).length % 2 === 0) return i;
  const close = /^[ \t]*```.*$/m.exec(text.slice(i));
  if (!close) return text.length;
  const end = text.indexOf("\n", i + close.index);
  return end < 0 ? text.length : end + 1;
}

export type Part = { kind: "text" | "added"; text: string };
/** The reply with what the owner added in between, in reading order. */
export function partsOf(text: string, added: Added[]): Part[] {
  const parts: Part[] = [];
  let from = 0;
  const cuts = added.map((a) => ({ text: a.text, cut: cutAt(text, a.at) })).sort((a, b) => a.cut - b.cut);
  for (const a of cuts) {
    if (text.slice(from, a.cut).trim()) parts.push({ kind: "text", text: text.slice(from, a.cut) });
    parts.push({ kind: "added", text: a.text });
    from = Math.max(from, a.cut);
  }
  if (text.slice(from).trim()) parts.push({ kind: "text", text: text.slice(from) });
  return parts;
}

/** `known` without the keys that now stand for another message: a sent message was changed and what followed it is gone. */
export function validKeys(known: Record<string, string>, before: Message[], now: Message[]): Record<string, string> {
  const idOf = (m: Message) => `${m.role}|${m.at}|${m.text}`;
  const was = new Map(before.map((m) => [m.key, idOf(m)]));
  const changed = new Set(now.filter((m) => was.has(m.key) && was.get(m.key) !== idOf(m)).map((m) => m.key));
  return Object.fromEntries(Object.entries(known).filter(([key]) => !changed.has(key)));
}

/** Stored messages have keys of their own (`m12`); those the phone heard itself keep theirs, so nothing on screen is rebuilt
 *  when the stored chat takes over. `known`: matches found before, by stored key. */
export function adoptKeys(
  before: Message[],
  stored: Message[],
  known: Record<string, string>,
): Record<string, string> {
  const keys = { ...known };
  const taken = new Set(Object.values(keys));
  const heard = before.filter((m) => m.key.includes(":") && !taken.has(m.key));
  let end = heard.length;
  for (const m of [...stored].reverse()) {
    if (keys[m.key]) continue;
    const at = heard.slice(0, end).findLastIndex((h) => h.role === m.role && h.text.trim() === m.text.trim());
    const match = heard[at];
    if (!match) continue;
    keys[m.key] = match.key;
    end = at;
  }
  return keys;
}
