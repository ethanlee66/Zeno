/** A started task as a conversation: what the owner said, what Zeno did for it, and how each turn ended. */

import { message, type Message, type MessageState, type Step } from "./chat.ts";
import type { Attachment } from "./files.ts";
import { list, obj, parseCard, str, type Card, type Json } from "./model.ts";
import { approveCardVerdict, sessionView, type Reply, type SessionPhase, type Verdict } from "./results.ts";

/** How many events one read asks for. The computer answers with the newest ones. */
export const EVENTS = 600;

export interface SessionEvent {
  seq: number;
  turn: number;
  kind: string;
  step: string;
  name: string;
  args: Json;
  ok: boolean;
  text: string;
  at: number;
}
/** A stored message; complete, while the event of a turn's start is cut after 400 characters. */
interface Said {
  role: string;
  text: string;
  turn: number;
  /** Written by the computer itself, e.g. that the plan was approved. */
  byZeno: boolean;
  files: Attachment[];
  at: number;
}
export interface Reading {
  sessionId: string;
  phase: SessionPhase;
  error: string;
  summary: string;
  turns: number;
  events: SessionEvent[];
  said: Said[];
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
  return {
    seq: whole(raw.seq),
    turn: whole(raw.turn) || 1,
    kind: str(raw.kind),
    step: str(raw.step_id),
    name: str(raw.name),
    args: obj(raw.arguments),
    ok: raw.ok !== false,
    text: str(raw.text).trim(),
    at: time(raw.ts),
  };
}

/** Named only: the phone can't fetch what a task was given. */
const parseFiles = (raw: unknown): Attachment[] =>
  list(raw)
    .map((i) => str(obj(i).name))
    .filter(Boolean)
    .map((name) => ({ id: "", name, size: null, kind: "file" }));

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
      byZeno: m.via === "zeno" || FROM_ZENO.test(text),
      files: parseFiles(m.inputs),
      at: time(m.at),
    };
  });
}

/** `null` when the computer could not tell. */
export function parseReading(reply: Reply): Reading | null {
  if (reply?.status !== 200) return null;
  const { body } = reply;
  return {
    ...sessionView(reply),
    sessionId: str(body.session_id),
    turns: whole(body.turn_count),
    events: list(body.events)
      .map(obj)
      .map(parseEvent)
      .filter((e) => e.seq > 0),
    said: parseSaid(obj(body.snapshot).messages),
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
  return hole ? fresh : [...known, ...fresh];
}

const WRAPPED = [
  /^主人针对本条待办[^\n]*的当前指令：\n([\s\S]*?)\n\n（(?:提示|注意)：当前会话已挂载/,
  /^Owner instruction for this todo[^\n]*:\n([\s\S]*?)\n\n\(Note: `zeno-mcp` is bound/,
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

/** The runners' names for the same few tools, as `toolTitle` knows them. */
const TOOLS: Record<string, string> = {
  bash: "Bash",
  run_command: "Bash",
  command_execution: "Bash",
  read: "Read",
  read_file: "Read",
  view_file: "Read",
  grep: "Grep",
  grep_search: "Grep",
  glob: "Glob",
  find_by_name: "Glob",
  list_dir: "Glob",
  write: "Write",
  write_file: "Write",
  write_to_file: "Write",
  edit: "Edit",
  edit_file: "Edit",
  multiedit: "Edit",
  notebookedit: "Edit",
  replace_file_content: "Edit",
  file_change: "Edit",
  webfetch: "WebFetch",
  read_url_content: "WebFetch",
  websearch: "WebSearch",
  search_web: "WebSearch",
};
const PATHS = ["Path", "path", "file_path", "TargetFile", "AbsolutePath", "DirectoryPath"];
const DETAILS = [
  ...["CommandLine", "command"],
  ...PATHS,
  ...["pattern", "Pattern", "query", "Query", "url", "Url", "Role", "role", "description"],
];

function shortPath(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length > 2 && path.length > 36 ? `…/${parts.slice(-2).join("/")}` : path;
}
function detailOf(args: Json): string {
  const key = DETAILS.find((k) => str(args[k]).trim());
  if (!key) return "";
  const value = str(args[key]).trim();
  return PATHS.includes(key) ? shortPath(value) : (value.split("\n")[0] ?? "");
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
  const bare = e.name.trim().toLowerCase().replace(/^mcp__.+?__/, "").replace(/^zeno_/, "");
  const tool = TOOLS[bare] ?? bare;
  // A tool without a title of its own is named in the details.
  const detail = [TOOLS[bare] ? "" : bare, detailOf(e.args)].filter(Boolean).join(" ");
  const step: Step = known ?? { id, tool, detail, state: "running" };
  if (!known) turn.steps.push(step);
  if (tool) step.tool = tool;
  if (detail.length > step.detail.length || !step.detail) step.detail = detail;
  if (e.kind === "tool_done") step.state = e.ok ? "ok" : "failed";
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

function replyOf(n: number, turn: Turn, reading: Reading, isLast: boolean): Message | null {
  const said = reading.said.filter((s) => s.turn === n && s.role === "assistant");
  const stored = said.map((s) => s.text).join("\n\n");
  const nothingStored = !reading.said.some((s) => s.role === "assistant");
  const state = endOf(turn, reading, isLast, STOPPED.test(stored));
  const fallback = isLast && nothingStored && state === "done" ? reading.summary : "";
  const text = withoutNext(stored.replace(STOPPED, "")) || withoutNext(turn.text) || withoutNext(fallback);
  const steps = settle(turn.steps, state);
  if (turn.error && state !== "failed") steps.push(errorStep(turn.error));
  if (!text && !steps.length && state === "done") return null;
  return message("assistant", text, {
    key: `t${n}:a`,
    at: said[0]?.at ?? turn.at,
    steps,
    state,
    error: state === "failed" ? (isLast && reading.error) || turn.error : "",
  });
}

function questionOf(n: number, turn: Turn, reading: Reading, prompt: string): { shown: Message; full: boolean } | null {
  const said = reading.said.find((s) => s.turn === n && s.role === "user");
  const raw = said?.text ?? turn.asked;
  const files = said?.files ?? [];
  const at = said?.at ?? turn.at;
  const key = `t${n}:u`;
  if (said?.byZeno || FROM_ZENO.test(raw)) {
    return { shown: message("event", zenoText(raw), { key, at }), full: false };
  }
  const text = ownerText(raw, files.length > 0);
  if (!text && !files.length) return null;
  if (n === 1 && text === raw.trim() && isTask(raw, prompt)) return null;
  return { shown: message("user", text, { key, at, files }), full: Boolean(said && text) };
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
    if (reply) lines.push({ message: reply, question: asked?.full ? asked.shown.text : null, answer: null });
  }
  return lines;
}

/** Rows that did not change stay the same objects, so they are not drawn again on every read. */
export function keepSame(before: Line[], after: Line[]): Line[] {
  const known = new Map(before.map((l) => [l.message.key, l]));
  const lines = after.map((l) => {
    const old = known.get(l.message.key);
    return old && JSON.stringify(old) === JSON.stringify(l) ? old : l;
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
/** Of approving a plan or sending it back. */
export function planVerdict(reply: Reply): Verdict {
  const code = reply?.body.code;
  const card = parseCard(reply?.body.proposal) ?? undefined;
  if (code === "not_allowed") return { outcome: "handled", card };
  if (code === "not_ready") return { outcome: "busy", card };
  if (code === "send_failed") return { outcome: "refused", reason: str(reply?.body.error) || undefined, card };
  return approveCardVerdict(reply);
}
