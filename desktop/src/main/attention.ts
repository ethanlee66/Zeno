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
/** `turn`: what the console needs to move a finished turn back to the to-dos; null when the row is not a to-do. */
export interface WaitingItem {
  kind: WaitingKind; title: string; at: number | null; action: DesktopAction;
  domain: string; proposalId: string | null; turn: Workbench | null;
}
export interface RunningItem { title: string; action: DesktopAction; domain: string; proposalId: string | null }
/** `time`: "HH:MM" when the to-do is due today at a time, also when that time has passed. */
export interface DueItem { title: string; overdue: boolean; time: string | null; action: DesktopAction }
export interface AlertItem { title: string; action: DesktopAction | null }
export interface Attention { alerts: AlertItem[]; waiting: WaitingItem[]; running: RunningItem[]; due: DueItem[] }

interface Todo {
  id: string; domain: string; done: boolean; rejected: boolean; text: string; text_untagged?: string;
  due: string | null; due_has_time: boolean; overdue: boolean; snooze: string | null; snoozed: boolean;
}
export interface Workbench { proposal_id?: string; proposal_status?: string; session_status?: string | null; finished_at?: string | null }
interface Topic { id: string; kind: "todo" | "session"; title: string; domain: string; todo_id: string | null; proposal_id?: string | null; state: string; unseen: boolean; updated_at: string }
interface Chat {
  id: string; domain?: string | null; title: string; updated_at: string; running: boolean; pending_permission: boolean;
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
  const overdue = todo.overdue || (todo.due_has_time ? at : dayEnd) <= now.getTime(), today = d.toDateString() === now.toDateString();
  if (!overdue && !today) return null;
  const pad = (n: number) => String(n).padStart(2, "0");
  return { overdue, time: today && todo.due_has_time ? `${pad(d.getHours())}:${pad(d.getMinutes())}` : null };
}

/** Only what the console compares, so that nothing else of the workbench makes the row look changed. */
const turnOf = (wb: Workbench): Workbench =>
  ({ proposal_id: wb.proposal_id, proposal_status: wb.proposal_status, session_status: wb.session_status, finished_at: wb.finished_at });

const PLACES = new Set<unknown>(["open-settings", "open-updates", "open-queue", "quick-add"]);

/** A place asked for by a page; null when it is none. */
export function parseDesktopAction(raw: unknown): DesktopAction | null {
  if (PLACES.has(raw)) return raw as DesktopAction;
  if (!raw || typeof raw !== "object") return null;
  const { open, id, domain, section } = raw as Record<string, unknown>;
  if (open === "settings") return section === "sources" || section === "brain" ? { open, section } : null;
  if (typeof id !== "string" || !id) return null;
  if (open === "todo") return typeof domain === "string" && domain ? { open, domain, id } : null;
  return open === "topic" || open === "chat" ? { open, id } : null;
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
  const plans = new Map(topics.filter((c) => c.state === "needs_owner" && c.todo_id).map((c) => [`${c.domain}:${c.todo_id}`, c.proposal_id ?? null]));

  for (const chat of chats.sessions) {
    const action: DesktopAction = { open: "chat", id: chat.id };
    const at = time(chat.updated_at), row = { title: plainTitle(chat.title), action, domain: chat.domain || "all", proposalId: null };
    if (chat.pending_permission) waiting.push({ kind: "permission", at, turn: null, ...row });
    else if (chat.running) running.push(row);
    else if (chat.pending_question && at !== null && now.getTime() - at < QUESTION_MAX_AGE_MS) waiting.push({ kind: "question", at, turn: null, ...row });
  }
  // A child topic of a to-do is that to-do, which has its own row below.
  for (const c of topics.filter((c) => c.kind === "session")) {
    const action: DesktopAction = { open: "topic", id: c.id };
    const at = time(c.updated_at), row = { title: plainTitle(c.title), action, domain: c.domain, proposalId: c.proposal_id ?? null };
    if (c.state === "needs_owner") waiting.push({ kind: "plan", at, turn: null, ...row });
    else if (c.state === "queued" || c.state === "running") running.push(row);
    else if (c.unseen && (c.state === "completed" || c.state === "failed")) waiting.push({ kind: c.state === "failed" ? "failed" : "finished", at, turn: null, ...row });
  }
  for (const [domain, todos] of Object.entries(overview.todos)) {
    for (const todo of todos) {
      const snoozedUntil = time(todo.snooze);
      if (todo.done || todo.rejected || (snoozedUntil !== null ? snoozedUntil > now.getTime() : todo.snoozed)) continue;
      const key = `${domain}:${todo.id}`, wb = overview.todo_workbenches?.[domain]?.[todo.id];
      const action: DesktopAction = { open: "todo", domain, id: todo.id }, title = plainTitle(todo.text_untagged ?? todo.text);
      const phase = agentPhase(key, wb, dismissed);
      const row = { title, action, domain, proposalId: wb?.proposal_id ?? null };
      if (phase === "running") { running.push(row); continue; }
      if (wb && phase) {
        const plan = phase === "finished" && plans.has(key);
        waiting.push({ kind: plan ? "plan" : phase, at: time(wb.finished_at), turn: turnOf(wb), ...row, proposalId: (plan && plans.get(key)) || row.proposalId });
        continue;
      }
      const when = dueOf(todo, now);
      if (when) due.push({ title, ...when, action });
    }
  }
  const asks = (w: WaitingItem) => (w.kind === "finished" || w.kind === "failed" ? 1 : 0);
  waiting.sort((a, b) => asks(a) - asks(b) || (b.at ?? 0) - (a.at ?? 0));
  // Overdue rows keep the order of the lists.
  due.sort((a, b) => Number(b.overdue) - Number(a.overdue) || (a.overdue ? 0 : (a.time ?? "99").localeCompare(b.time ?? "99")));
  const alerts = (status.health?.alerts ?? []).filter((a) => a.level === "error").map((a) => ({ title: alertTitle(a.message), action: alertAction(a) }));
  return { alerts, waiting, running, due };
}
