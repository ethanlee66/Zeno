/** A started task as a conversation: what the owner said, what Zeno did for it, and how each turn ended. */

import { message, type Message, type MessageState, type Step } from "./chat.ts";
import type { Attachment } from "./files.ts";
import { list, obj, parseCard, str, type Card, type Json } from "./model.ts";
import { parseImages, sameList, type StoredImage } from "./replyImages.ts";
import { common, sessionView, type Reply, type SessionPhase, type Verdict } from "./results.ts";
import { WAITING_STEP, canonicalTool, extractPlan, hasArgs, stepDetail, summarizeThought, type TracePlan } from "./trace.ts";

/** How many events one read asks for. The computer answers with the newest ones. */
export const EVENTS = 600;

export interface SessionEvent {
  seq: number;
  turn: number;
  kind: string;
  /** `rewind`: the turns from this one on were removed. */
  from: number;
  step: string;
  /** Worked out once when the event arrives: every read goes through all events again. */
  tool: string;
  detail: string;
  args: Json | null;
  plan: TracePlan | undefined;
  ok: boolean;
  text: string;
  summary: string;
  durationMs: number | null;
  ts: string;
  at: number;
}
/** The predicted next input from the last assistant turn. */
export interface NextInput {
  text: string;
  release: boolean;
}
/** A stored message; complete, while the event of a turn's start is cut after 400 characters. */
interface Said {
  role: string;
  text: string;
  turn: number;
  /** Written by the computer itself, e.g. that the plan was approved. */
  byZeno: boolean;
  /** Written by Zeno in the chat and passed on for the owner. */
  relayed: boolean;
  /** Sent while the turn ran, which took it in. */
  steer: boolean;
  files: Attachment[];
  images: StoredImage[];
  next: NextInput | null;
  at: number;
}
export interface Reading {
  sessionId: string;
  phase: SessionPhase;
  /** The running turn needs an answer or an approval, given in the runner's own app. */
  waiting: boolean;
  /** The session in the runner's own app. */
  link: string;
  error: string;
  summary: string;
  turns: number;
  events: SessionEvent[];
  said: Said[];
  next: NextInput | null;
  card: Card | null;
}
/** One row of the conversation. `question`: what to send again if this reply failed. `answer`: what the owner said next. */
export interface Line {
  message: Message;
  question: string | null;
  answer: string | null;
}

const whole = (v: unknown): number => (typeof v === "number" && v > 0 ? Math.floor(v) : 0);
const time = (v: unknown): number => Date.parse(str(v)) || 0;

function parseEvent(raw: Json): SessionEvent {
  const dur = typeof raw.duration_ms === "number" && Number.isFinite(raw.duration_ms) ? raw.duration_ms : null;
  const name = str(raw.name);
  const args = obj(raw.arguments);
  return {
    seq: whole(raw.seq),
    turn: whole(raw.turn) || 1,
    kind: str(raw.kind),
    from: whole(raw.from_turn),
    step: str(raw.step_id),
    tool: canonicalTool(name),
    detail: stepDetail(name, args),
    args: hasArgs(args) ? args : null,
    plan: extractPlan(name, args),
    ok: raw.ok !== false,
    text: str(raw.text).trim(),
    summary: str(raw.summary).trim(),
    durationMs: dur,
    ts: str(raw.ts).trim(),
    at: time(raw.ts),
  };
}

/** Named only: the phone can't fetch what a task was given. */
const parseFiles = (raw: unknown): Attachment[] =>
  list(raw)
    .map((i) => str(obj(i).name))
    .filter(Boolean)
    .map((name) => ({ id: "", name, size: null, kind: "file" }));

const parseNextInput = (raw: unknown): NextInput | null => {
  const n = obj(raw);
  const text = str(n.text).trim();
  return text ? { text, release: str(n.kind) === "release" } : null;
};

const VIA_CHAT = "zeno_chat";
const FROM_ZENO = /^## .+ \[ref:\w+\]/;
/** Other runners do not number their messages; the n-th one of a side then belongs to turn n. */
function parseSaid(raw: unknown): Said[] {
  const all = list(raw).map(obj);
  const numbered = all.some((m) => whole(m.turn) > 0);
  const seen: Record<string, number> = {};
  return all.map((m) => {
    const role = str(m.role);
    const nth = (seen[role] = (seen[role] ?? 0) + 1);
    const text = str(m.text);
    return {
      role,
      text,
      turn: (numbered && whole(m.turn)) || nth,
      byZeno: m.via === "zeno" || (m.via !== VIA_CHAT && FROM_ZENO.test(text)),
      relayed: m.via === VIA_CHAT,
      steer: m.steer === true,
      files: parseFiles(m.inputs),
      images: parseImages(m.images),
      next: role === "assistant" ? parseNextInput(m.next) : null,
      at: time(m.at),
    };
  });
}

/** `null` when the computer could not tell. */
export function parseReading(reply: Reply): Reading | null {
  if (reply?.status !== 200) return null;
  const { body } = reply;
  const snap = obj(body.snapshot);
  const said = parseSaid(snap.messages);
  const last = said.at(-1);
  const view = sessionView(reply);
  return {
    ...view,
    waiting: view.phase === "running" && snap.waiting_for_owner === true,
    link: str(snap.link),
    sessionId: str(body.session_id),
    turns: whole(body.turn_count),
    events: list(body.events)
      .map(obj)
      .map(parseEvent)
      .filter((e) => e.seq > 0),
    said,
    next: last?.role === "assistant" ? last.next : null,
    card: parseCard(body.proposal),
  };
}

export const lastSeq = (events: SessionEvent[]): number => events.reduce((max, e) => Math.max(max, e.seq), 0);

/** Adds what is new. After a long break the answer may begin later than what is known ends; then only the new part is kept,
 *  because steps whose end is missing would seem to run forever. */
export function mergeEvents(known: SessionEvent[], next: SessionEvent[]): SessionEvent[] {
  const last = lastSeq(known);
  const fresh = next.filter((e) => e.seq > last);
  const first = fresh[0];
  if (!first) return known;
  const hole = last > 0 && next.length >= EVENTS && first.seq > last + 1;
  return dropRewound(hole ? fresh : [...known, ...fresh]);
}

/** Without the turns that were removed later. The events that say so stay: reading goes on behind them. */
function dropRewound(events: SessionEvent[]): SessionEvent[] {
  const rewinds = events.filter((e) => e.kind === "rewind" && e.from > 0);
  return events.filter((e) => e.kind === "rewind" || !rewinds.some((r) => e.seq < r.seq && e.turn >= r.from));
}

const WRAPPED = [
  /^主人针对本条待办[^\n]*的当前指令：\n([\s\S]*?)\n\n（(?:提示|注意)：当前会话已挂载/,
  /^Owner instruction for this todo[^\n]*:\n([\s\S]*?)\n\n\(Note: `zeno-mcp` is bound/,
  // Passed on by Zeno.
  /^针对本条待办[^\n]*由 Zeno 转达[^\n]*：\n([\s\S]*?)\n\n（注意：当前会话已挂载/,
  /^Current instruction for this todo[^\n]*Zeno passed it on[^\n]*:\n([\s\S]*?)\n\n\(Note: `zeno-mcp` is bound/,
];
const FILES_TAG = /(?:^|\n+)\[(?:附件：|Attachments:\s*)[^\]]+\]\s*$/;
/** The owner's own words, without what the computer puts around them. */
export function ownerText(raw: string, hasFiles: boolean): string {
  const inner = WRAPPED.map((w) => w.exec(raw)?.[1]).find((m) => m !== undefined);
  const text = (inner ?? raw).trim();
  return hasFiles ? text.replace(FILES_TAG, "").trim() : text;
}

const NOTE = /(?:修改意见：|previous design:)\n([\s\S]*?)\n\n(?:请据此|Update the design)/;
/** The headline of a message the computer wrote, and the owner's note in it. */
function zenoText(raw: string): string {
  const head = (raw.split("\n")[0] ?? "").replace(/^#+\s*/, "").replace(/\s*\[ref:\w+\]\s*$/, "");
  return [head, NOTE.exec(raw)?.[1]].filter(Boolean).join("\n");
}

/** The first message of an approved task is the whole task with all its rules; it has a place of its own. */
function isTask(text: string, prompt: string): boolean {
  const head = prompt.trim().slice(0, 120);
  return head !== "" && text.includes(head);
}

const TICKS = "```";
const NEXT = "zeno-next";
/** The last line may still become the start of a `zeno-next` block. */
function isHalfFence(line: string, inCode: boolean): boolean {
  const text = line.trim();
  if (!text) return false;
  if (!text.startsWith(TICKS)) return TICKS.startsWith(text);
  const info = text.slice(TICKS.length).trim();
  return info ? NEXT.startsWith(info) : !inCode;
}
/** Without the guess at the owner's next message that a session ends with. Same rules as the console. */
export function withoutNext(text: string): string {
  if (!text.includes("`")) return text;
  const lines = text.split("\n");
  const kept: string[] = [];
  let inNext = false;
  let inCode = false;
  lines.forEach((line, i) => {
    const fence = line.trim().startsWith(TICKS);
    if (inNext) {
      inNext = !fence;
      return;
    }
    if (fence && line.trim().slice(TICKS.length).trim() === NEXT) {
      inNext = true;
      return;
    }
    if (i === lines.length - 1 && isHalfFence(line, inCode)) return;
    if (fence) inCode = !inCode;
    kept.push(line);
  });
  return kept.length === lines.length ? text : kept.join("\n").trimEnd();
}

/** What the events tell about one turn. */
interface Turn {
  steps: Step[];
  text: string;
  /** The kind of the last event, to tell a text that goes on from a new one. */
  last: string;
  asked: string;
  ended: boolean;
  failed: boolean;
  error: string;
  at: number;
}
const newTurn = (at: number): Turn => ({
  steps: [],
  text: "",
  last: "",
  asked: "",
  ended: false,
  failed: false,
  error: "",
  at,
});

function putStep(turn: Turn, e: SessionEvent): void {
  const id = e.step || `seq-${e.seq}`;
  const known = turn.steps.find((s) => s.id === id);
  const { tool, detail, args, plan } = e;
  const step: Step = known ?? { id, tool, detail, state: "running" };
  if (!known) turn.steps.push(step);
  if (tool) step.tool = tool;
  if (detail.length > step.detail.length || !step.detail) step.detail = detail;
  if (args) step.args = args;
  if (plan) step.plan = plan;
  if (e.summary) step.output = e.summary;
  if (e.durationMs !== null) step.durationMs = e.durationMs;
  if (e.ts && !step.at) step.at = e.ts;
  if (e.kind === "tool_done") step.state = e.ok ? "ok" : "failed";
}

function putThought(turn: Turn, e: SessionEvent): void {
  if (!e.text) return;
  const prev = turn.steps.at(-1);
  if (prev?.kind === "thinking" && turn.last === "thinking") {
    prev.output = prev.output ? `${prev.output}\n${e.text}` : e.text;
    prev.detail ||= summarizeThought(e.text, "");
    return;
  }
  turn.steps.push({
    id: `thought-${e.seq}`,
    kind: "thinking",
    tool: "thinking",
    detail: summarizeThought(e.text, ""),
    state: "ok",
    output: e.text,
  });
}

function addEvent(turn: Turn, e: SessionEvent): void {
  switch (e.kind) {
    case "turn_start":
      turn.asked ||= e.text;
      break;
    case "turn_end":
      turn.ended = true;
      turn.failed = !e.ok;
      if (!e.ok) turn.error = e.text || turn.error;
      break;
    case "tool_start":
    case "tool_done":
      putStep(turn, e);
      break;
    case "thinking":
      putThought(turn, e);
      break;
    case "text":
      if (!e.text) return;
      turn.text += `${turn.text && (turn.last === "text" ? "\n" : "\n\n")}${e.text}`;
      break;
    case "error":
      turn.error = e.text || turn.error;
      break;
  }
  turn.last = e.kind;
}

function turnsOf(events: SessionEvent[]): Map<number, Turn> {
  const turns = new Map<number, Turn>();
  for (const e of events) {
    if (e.kind === "rewind") continue;
    const turn = turns.get(e.turn) ?? newTurn(e.at);
    turns.set(e.turn, turn);
    addEvent(turn, e);
  }
  return turns;
}

const STOPPED = /\s*(?:（已停止）|\(Stopped\))\s*$/;

/** A turn that is over keeps nothing running. */
function settle(steps: Step[], state: MessageState): Step[] {
  if (state === "running") return steps;
  return steps.map((s) => (s.state === "running" ? { ...s, state: state === "done" ? "ok" : "stopped" } : s));
}

function endOf(turn: Turn, reading: Reading, isLast: boolean, stopped: boolean): MessageState {
  if (isLast && reading.phase === "running") return "running";
  if (isLast && reading.phase === "failed") return "failed";
  if (stopped || (isLast && reading.phase === "cancelled")) return "stopped";
  return turn.failed ? "failed" : "done";
}

/** An error the turn got over, among its steps. */
const errorStep = (error: string): Step => ({
  id: "error",
  tool: "",
  detail: error.split("\n")[0] ?? "",
  state: "failed",
});

const waitingStep = (link: string): Step => ({
  id: WAITING_STEP,
  tool: WAITING_STEP,
  detail: "",
  state: "running",
  ...(link ? { args: { url: link } } : {}),
});

function replyOf(n: number, turn: Turn, reading: Reading, isLast: boolean): Message | null {
  const said = reading.said.filter((s) => s.turn === n && s.role === "assistant");
  const stored = said.map((s) => s.text).join("\n\n");
  const nothingStored = !reading.said.some((s) => s.role === "assistant");
  const state = endOf(turn, reading, isLast, STOPPED.test(stored));
  const fallback = isLast && nothingStored && state === "done" ? reading.summary : "";
  const text = withoutNext(stored.replace(STOPPED, "")) || withoutNext(turn.text) || withoutNext(fallback);
  const steps = settle(turn.steps, state);
  if (turn.error && state !== "failed") steps.push(errorStep(turn.error));
  if (isLast && reading.waiting) steps.push(waitingStep(reading.link));
  if (!text && !steps.length && state === "done") return null;
  return message("assistant", text, {
    key: `t${n}:a`,
    at: said[0]?.at ?? turn.at,
    images: said.flatMap((s) => s.images),
    steps,
    state,
    error: state === "failed" ? (isLast && reading.error) || turn.error : "",
  });
}

function questionOf(n: number, turn: Turn, reading: Reading, prompt: string): { shown: Message; full: boolean } | null {
  const said = reading.said.find((s) => s.turn === n && s.role === "user" && !s.steer);
  const raw = said?.text ?? turn.asked;
  const files = said?.files ?? [];
  const at = said?.at ?? turn.at;
  const key = `t${n}:u`;
  if (said?.byZeno || (!said?.relayed && FROM_ZENO.test(raw))) {
    return { shown: message("event", zenoText(raw), { key, at }), full: false };
  }
  const text = ownerText(raw, files.length > 0);
  if (!text && !files.length) return null;
  if (n === 1 && text === raw.trim() && isTask(raw, prompt)) return null;
  return { shown: message("user", text, { key, at, files, ...(said?.relayed ? { relayed: true } : {}) }), full: Boolean(said && text) };
}

/** `prompt`: the task's own text, which is not repeated as a message. */
export function linesOf(reading: Reading, events: SessionEvent[], prompt: string): Line[] {
  const turns = turnsOf(events);
  const numbers = new Set([...turns.keys(), ...reading.said.map((s) => s.turn)]);
  const last = Math.max(1, reading.turns, ...numbers);
  numbers.add(last);
  const lines: Line[] = [];
  for (const n of [...numbers].sort((a, b) => a - b)) {
    const turn = turns.get(n) ?? newTurn(0);
    const asked = questionOf(n, turn, reading, prompt);
    const reply = replyOf(n, turn, reading, n === last);
    if (asked) {
      const before = lines.at(-1);
      if (before && asked.shown.role === "user") before.answer = asked.shown.text;
      lines.push({ message: asked.shown, question: null, answer: null });
    }
    reading.said.filter((s) => s.turn === n && s.steer).forEach((s, i) => {
      lines.push({ message: message("user", s.text, { key: `t${n}:s${i}`, at: s.at }), question: null, answer: null });
    });
    if (reply) lines.push({ message: reply, question: asked?.full ? asked.shown.text : null, answer: null });
  }
  return lines;
}

/** The first message of a topic that Zeno opened is the whole task with its rules; Zeno's instruction stands in for it. */
export function withLead(lines: Line[], lead: string | null): Line[] {
  if (!lead || lines[0]?.message.role === "user") return lines;
  return [{ message: message("user", lead, { key: "lead", relayed: true }), question: null, answer: null }, ...lines];
}

/** The same object as long as its event is known; the text only counts when the events were read anew. */
const sameJson = (a: unknown, b: unknown): boolean => a === b || JSON.stringify(a) === JSON.stringify(b);

function sameSteps(a: Step[], b: Step[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const x = a[i]!, y = b[i]!;
    if (
      x.id !== y.id ||
      x.kind !== y.kind ||
      x.tool !== y.tool ||
      x.detail !== y.detail ||
      x.state !== y.state ||
      x.output !== y.output ||
      x.durationMs !== y.durationMs ||
      !sameJson(x.plan, y.plan) ||
      !sameJson(x.args, y.args)
    ) {
      return false;
    }
  }
  return true;
}

function sameFiles(a: Attachment[], b: Attachment[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const x = a[i]!, y = b[i]!;
    if (x.id !== y.id || x.name !== y.name || x.size !== y.size || x.kind !== y.kind) return false;
  }
  return true;
}

function sameLine(a: Line, b: Line): boolean {
  if (a === b) return true;
  if (a.question !== b.question || a.answer !== b.answer) return false;
  const x = a.message, y = b.message;
  if (
    x.key !== y.key || x.role !== y.role || x.text !== y.text || x.at !== y.at ||
    x.state !== y.state || x.error !== y.error || x.about !== y.about || x.relayed !== y.relayed ||
    x.cards.length !== y.cards.length ||
    x.drafts.length !== y.drafts.length || x.helpers.length !== y.helpers.length ||
    x.asks.length !== y.asks.length || x.added.length !== y.added.length
  ) return false;
  if (!sameSteps(x.steps, y.steps) || !sameFiles(x.files, y.files) || !sameList(x.images, y.images)) return false;
  if (x.cards.length || x.drafts.length || x.helpers.length || x.asks.length || x.added.length) {
    return JSON.stringify(x) === JSON.stringify(y);
  }
  return true;
}

/** Rows that did not change stay the same objects, so they are not drawn again on every read. */
export function keepSame(before: Line[], after: Line[]): Line[] {
  const known = new Map(before.map((l) => [l.message.key, l]));
  const lines = after.map((l) => {
    const old = known.get(l.message.key);
    return old && sameLine(old, l) ? old : l;
  });
  return lines.length === before.length && lines.every((l, i) => l === before[i]) ? before : lines;
}

/** The card as the list or the session's last answer has it, whichever is newer. */
export function newerCard(listed: Card, read: Card | null | undefined): Card {
  const isNewer = read?.id === listed.id && read.updatedAt > listed.updatedAt;
  return isNewer ? { ...read, running: listed.running } : listed;
}

/** The plan is the last answer, which has a place of its own while the owner decides on it. */
export function withoutPlan(lines: Line[]): Line[] {
  const last = lines.at(-1);
  if (last?.message.role !== "assistant") return lines;
  const rest = lines.slice(0, -1);
  return last.message.steps.length ? [...rest, { ...last, message: { ...last.message, text: "" } }] : rest;
}

export interface Plan {
  text: string;
  /** The computer's own words when files were changed although only a plan was asked for. */
  warning: string;
  /** Goes along with the approval, so a plan that was replaced meanwhile is refused. */
  hash: string;
}
export function parsePlan(reply: Reply): Plan | null {
  const hash = str(reply?.body.plan_hash);
  if (reply?.status !== 200 || !hash) return null;
  return { text: str(reply.body.plan).trim(), warning: str(reply.body.design_warning), hash };
}

/** Longer notes would be cut by the computer. */
export const NOTE_MAX = 800;
/** The session a plan belongs to. */
export type PlanAt = Pick<Card, "domain" | "id">;
export const planPath = ({ domain, id }: PlanAt, action: "" | "/approve" | "/revise" = ""): string =>
  `/api/proposals/${encodeURIComponent(domain)}/${encodeURIComponent(id)}/design${action}`;
/** Names the plan that was on screen; the computer refuses any other. */
export const approvalOf = (plan: Plan): Json => ({ expected_hash: plan.hash });

/** The same words as in the console. */
const YES =
  /^(?:批准|同意|可以|没问题|好的?|行|通过|ok(?:ay)?|yes|approved?|lgtm|go(?: ahead)?)(?:[，,\s]*(?:按方案做|做吧|开始吧?|执行吧?|了|吧))?[\s。.!！~～]*$/i;
/** Agreeing in writing starts nothing, and it is no change to the plan either. */
export const isApproval = (note: string): boolean => YES.test(note.trim());

/** Of approving a plan or sending it back. */
export function planVerdict(reply: Reply): Verdict {
  if (!reply) return { outcome: "unknown" };
  const { status, body } = reply;
  const card = parseCard(body.proposal) ?? undefined;
  if (status === 200) return { outcome: "started", card };
  if (body.code === "send_failed") return { outcome: "refused", reason: str(body.error) || undefined, card };
  if (status !== 409) return { ...common(reply), card };
  if (body.code === "hash_mismatch") return { outcome: "changed", card };
  return { outcome: body.code === "not_ready" ? "busy" : "handled", card };
}
