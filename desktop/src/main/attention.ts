/** What the tray shows: what waits for the owner, what Zeno works on, what is due and what is broken. Free of Electron
 *  imports for node:test. The to-do rules are those of the console's list (`web/src/utils/todoMeta.ts`);
 *  `web/tests/trayAttention.test.mjs` compares the two. */

/** Places in the console the tray and the app menu can open. */
export type DesktopAction =
  | "open-settings" | "open-updates" | "open-queue" | "quick-add"
  | { open: "todo"; domain: string; id: string }
  | { open: "topic"; id: string }
  | { open: "chat"; id: string }
  | { open: "settings"; section: "sources" | "brain" };

/** `permission`: a tool call to allow. `plan`: a plan to approve. `question`: Zeno asked something. */
export type WaitingKind = "permission" | "plan" | "question" | "finished" | "failed";
export interface WaitingItem { kind: WaitingKind; title: string; at: number | null; action: DesktopAction }
export interface RunningItem { title: string; action: DesktopAction }
/** `time`: "HH:MM" when the to-do is due at a time. */
export interface DueItem { title: string; overdue: boolean; time: string | null; action: DesktopAction }
export interface AlertItem { title: string; action: DesktopAction | null }
export interface Attention { alerts: AlertItem[]; waiting: WaitingItem[]; running: RunningItem[]; due: DueItem[] }

interface Todo {
  id: string; domain: string; done: boolean; rejected: boolean; text: string; text_untagged?: string;
  due: string | null; due_has_time: boolean; overdue: boolean; snooze: string | null; snoozed: boolean;
}
interface Workbench { proposal_id?: string; proposal_status?: string; session_status?: string | null; finished_at?: string | null }
interface Topic { id: string; kind: "todo" | "session"; title: string; domain: string; todo_id: string | null; state: string; unseen: boolean; updated_at: string }
interface Chat {
  id: string; title: string; updated_at: string; running: boolean; pending_permission: boolean;
  pending_question?: boolean; children?: Topic[];
}
interface Alert { key: string; kind?: string; level: string; message: string }

export interface AttentionSource {
  overview: { todos: Record<string, Todo[]>; todo_workbenches?: Record<string, Record<string, Workbench>> };
  chats: { sessions: Chat[] };
  status: { health?: { alerts?: Alert[] } | null };
}

/** Finished turns the owner moved back to the to-dos in the console: `domain:id` → turn. */
export type DismissedTurns = Record<string, string>;

const RUNNING = new Set(["running", "working", "in_progress", "executing", "queued", "pending", "waiting", "starting"]);
/** A question nobody answered for this long is no longer worth a number in the menu bar. */
const QUESTION_MAX_AGE_MS = 3 * 86_400_000;

const time = (iso: string | null | undefined): number | null => {
  const ms = Date.parse(iso ?? "");
  return Number.isNaN(ms) ? null : ms;
};

function turnToken(wb: Workbench): string | null {
  if (wb.finished_at) return `t:${wb.finished_at}`;
  return wb.proposal_id ? `p:${wb.proposal_id}:${wb.session_status ?? wb.proposal_status ?? ""}` : null;
}

function agentPhase(key: string, wb: Workbench | undefined, dismissed: DismissedTurns): "running" | "finished" | "failed" | null {
  if (!wb) return null;
  const status = (wb.session_status ?? "").toLowerCase();
  if (RUNNING.has(status) || wb.proposal_status === "executing") return "running";
  const token = turnToken(wb);
  if (token && dismissed[key] === token) return null;
  if (status === "failed" || status === "error" || wb.proposal_status === "failed") return "failed";
  return status === "completed" && time(wb.finished_at) !== null ? "finished" : null;
}

function dueOf(todo: Todo, now: Date): Pick<DueItem, "overdue" | "time"> | null {
  const at = time(todo.due);
  if (at === null) return null;
  const d = new Date(at);
  const dayEnd = new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1).getTime();
  if (todo.overdue || (todo.due_has_time ? at : dayEnd) <= now.getTime()) return { overdue: true, time: null };
  if (d.toDateString() !== now.toDateString()) return null;
  const pad = (n: number) => String(n).padStart(2, "0");
  return { overdue: false, time: todo.due_has_time ? `${pad(d.getHours())}:${pad(d.getMinutes())}` : null };
}

/** Text of a menu row: no Markdown, one line. */
export function plainTitle(raw: string): string {
  const plain = raw
    .replace(/\[([^\]\n]+)\]\([^)\s]+\)/g, "$1").replace(/\*\*|~~|`/g, "").replace(/https?:\/\/\S+/g, "")
    .replace(/\s+/g, " ").replace(/[：:]\s*$/, "").trim();
  return plain || raw.trim();
}

/** The first clause of an alert; the console shows the whole message. */
const alertTitle = (message: string): string => plainTitle(message.split(/[，。；]|[,;.]\s/)[0]);

function alertAction(a: Alert): DesktopAction | null {
  if (a.kind === "brain") return { open: "settings", section: "brain" };
  return a.key.startsWith("source:") && a.key !== "source:zeno_sync" ? { open: "settings", section: "sources" } : null;
}

export function buildAttention({ overview, chats, status }: AttentionSource, dismissed: DismissedTurns, now: Date): Attention {
  const waiting: WaitingItem[] = [], running: RunningItem[] = [], due: DueItem[] = [];
  const topics = chats.sessions.flatMap((s) => s.children ?? []);
  const plans = new Set(topics.filter((c) => c.state === "needs_owner" && c.todo_id).map((c) => `${c.domain}:${c.todo_id}`));

  for (const chat of chats.sessions) {
    const action: DesktopAction = { open: "chat", id: chat.id };
    const at = time(chat.updated_at), title = plainTitle(chat.title);
    if (chat.pending_permission) waiting.push({ kind: "permission", title, at, action });
    else if (chat.running) running.push({ title, action });
    else if (chat.pending_question && at !== null && now.getTime() - at < QUESTION_MAX_AGE_MS) waiting.push({ kind: "question", title, at, action });
  }
  // A child topic of a to-do is that to-do, which has its own row below.
  for (const c of topics.filter((c) => c.kind === "session")) {
    const action: DesktopAction = { open: "topic", id: c.id };
    const at = time(c.updated_at), title = plainTitle(c.title);
    if (c.state === "needs_owner") waiting.push({ kind: "plan", title, at, action });
    else if (c.state === "queued" || c.state === "running") running.push({ title, action });
    else if (c.unseen && (c.state === "completed" || c.state === "failed")) waiting.push({ kind: c.state === "failed" ? "failed" : "finished", title, at, action });
  }
  for (const [domain, todos] of Object.entries(overview.todos)) {
    for (const todo of todos) {
      const snoozedUntil = time(todo.snooze);
      if (todo.done || todo.rejected || (snoozedUntil !== null ? snoozedUntil > now.getTime() : todo.snoozed)) continue;
      const key = `${domain}:${todo.id}`, wb = overview.todo_workbenches?.[domain]?.[todo.id];
      const action: DesktopAction = { open: "todo", domain, id: todo.id }, title = plainTitle(todo.text_untagged ?? todo.text);
      const phase = agentPhase(key, wb, dismissed);
      if (phase === "running") { running.push({ title, action }); continue; }
      if (phase) {
        const kind = phase === "finished" && plans.has(key) ? "plan" : phase;
        waiting.push({ kind, title, at: time(wb?.finished_at), action });
        continue;
      }
      const when = dueOf(todo, now);
      if (when) due.push({ title, ...when, action });
    }
  }
  const asks = (w: WaitingItem) => (w.kind === "finished" || w.kind === "failed" ? 1 : 0);
  waiting.sort((a, b) => asks(a) - asks(b) || (b.at ?? 0) - (a.at ?? 0));
  due.sort((a, b) => Number(b.overdue) - Number(a.overdue) || (a.time ?? "99").localeCompare(b.time ?? "99"));
  const alerts = (status.health?.alerts ?? []).filter((a) => a.level === "error").map((a) => ({ title: alertTitle(a.message), action: alertAction(a) }));
  return { alerts, waiting, running, due };
}
