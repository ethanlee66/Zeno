import { tr } from "../i18n";
import type { ChatSessionSummary, ChildView, OverviewResponse, TodoItem, TodoWorkbenchSummary } from "../types";
import { hasUnseenReply, isHandoffDismissed, replyFinishedAt } from "./replySeen";

export type DueState = "overdue" | "soon" | "normal";
export type AttentionKind = "overdue" | "today";
export interface AttentionCounts { overdue: number; today: number; }

const DAY_MS = 86_400_000;
const pad = (n: number) => String(n).padStart(2, "0");
const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate());
const dayDiff = (d: Date, now: Date) => Math.round((startOfDay(d).getTime() - startOfDay(now).getTime()) / DAY_MS);
const parseIso = (iso: string | null | undefined) => { if (!iso) return null; const d = new Date(iso); return Number.isNaN(d.getTime()) ? null : d; };
const hhmm = (d: Date) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;

export const localDateStr = (d: Date): string => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;

export function formatWhen(iso: string | null | undefined, hasTime: boolean, now = new Date()): string {
  const d = parseIso(iso);
  if (!d) return iso || "";
  const diff = dayDiff(d, now);
  const w = tr().todos.when;
  const day = diff === 0 ? w.today : diff === 1 ? w.tomorrow : diff === -1 ? w.yesterday
    : d.getFullYear() === now.getFullYear() ? `${pad(d.getMonth() + 1)}-${pad(d.getDate())}` : localDateStr(d);
  return hasTime ? `${day} ${hhmm(d)}` : day;
}

export function dueDeadline(item: Pick<TodoItem, "due" | "due_has_time">): Date | null {
  const d = parseIso(item.due);
  return !d ? null : item.due_has_time ? d : new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1);
}

export function dueState(item: TodoItem, now = new Date()): DueState | null {
  const deadline = dueDeadline(item);
  if (!deadline) return null;
  if (item.done) return "normal";
  if (item.overdue || deadline.getTime() <= now.getTime()) return "overdue";
  return deadline.getTime() - now.getTime() <= DAY_MS ? "soon" : "normal";
}

export function isSnoozedNow(item: TodoItem, now = new Date()): boolean {
  if (item.done) return false;
  const s = parseIso(item.snooze);
  return s ? s.getTime() > now.getTime() : Boolean(item.snoozed);
}

export const isOverdueOpen = (item: TodoItem, now = new Date()): boolean => !item.done && !isSnoozedNow(item, now) && dueState(item, now) === "overdue";

export function isDueTodayOpen(item: TodoItem, now = new Date()): boolean {
  if (item.done || isSnoozedNow(item, now)) return false;
  const d = parseIso(item.due);
  return Boolean(d && dayDiff(d, now) === 0 && dueState(item, now) !== "overdue");
}

export function attentionCounts(items: TodoItem[], now = new Date()): AttentionCounts {
  let overdue = 0, today = 0;
  for (const it of items) { if (isOverdueOpen(it, now)) overdue++; else if (isDueTodayOpen(it, now)) today++; }
  return { overdue, today };
}

const RUNNING_STATUSES = new Set(["running", "working", "in_progress", "executing", "queued", "pending", "waiting", "starting"]);

export const isSessionRunning = (wb: TodoWorkbenchSummary): boolean =>
  RUNNING_STATUSES.has((wb.session_status ?? "").toLowerCase()) || wb.proposal_status === "executing";

const isSessionFailed = (wb: TodoWorkbenchSummary): boolean =>
  ["failed", "error"].includes((wb.session_status ?? "").toLowerCase()) || wb.proposal_status === "failed";

/** Whether any to-do has a finished session whose reply was not opened yet. */
export const hasUnseenTodoReply = (data: Pick<OverviewResponse, "todos" | "todo_workbenches">): boolean =>
  Object.values(data.todos).flat().some((item) => sessionSignal(item, data.todo_workbenches?.[item.domain]?.[item.id]) === "reply");

/** When an agent last finished something, in ms; 0: nothing yet. `unread` are threads with a reply nobody looked at. */
export function lastFinishedAt(
  data: Pick<OverviewResponse, "todo_workbenches"> | null, topics: ReadonlyArray<Pick<ChildView, "state" | "updated_at">>, unread: ReadonlyArray<Pick<ChatSessionSummary, "updated_at">>,
): number {
  const todos = Object.values(data?.todo_workbenches ?? {}).flatMap((byId) => Object.values(byId)).map((wb) => replyFinishedAt(wb) ?? 0);
  const chats = [...topics.filter((topic) => topic.state === "completed"), ...unread].map((chat) => Date.parse(chat.updated_at) || 0);
  return Math.max(0, ...todos, ...chats);
}

/** Whose turn it is on a to-do an agent worked on: the agent is `running`, or it `finished` (with a reply, seen or not,
 *  or by failing) and the owner has not closed, snoozed, continued or moved it back to to-dos. */
export function agentPhase(item: TodoItem, wb?: TodoWorkbenchSummary | null): "running" | "finished" | null {
  if (item.done || !wb) return null;
  if (isSessionRunning(wb)) return "running";
  if (isHandoffDismissed(item, wb)) return null;
  return isSessionFailed(wb) || replyFinishedAt(wb) !== null ? "finished" : null;
}

/** What the queue says about a to-do's last session: running, failed, or finished with a reply not looked at yet.
 *  Stopped sessions, seen replies and turns that ended without a reply (`idle`) say nothing. */
export function sessionSignal(item: TodoItem, wb?: TodoWorkbenchSummary | null): "running" | "failed" | "reply" | null {
  if (!wb) return null;
  const phase = agentPhase(item, wb);
  if (phase !== "finished") return phase;
  if (isSessionFailed(wb)) return "failed";
  return hasUnseenReply(item, wb) ? "reply" : null;
}

export function matchesAttention(item: TodoItem, kind: AttentionKind, now = new Date()): boolean {
  if (kind === "overdue") return isOverdueOpen(item, now);
  return isDueTodayOpen(item, now);
}

export function snoozePreset(kind: "tonight" | "tomorrow" | "inTwoDays" | "nextMonday", now = new Date()): string {
  const d = startOfDay(now);
  if (kind === "tonight") return `${localDateStr(d)}T18:00`;
  d.setDate(d.getDate() + (kind === "tomorrow" ? 1 : kind === "inTwoDays" ? 2 : (8 - d.getDay()) % 7 || 7));
  return `${localDateStr(d)}T09:00`;
}

export function dueInputParts(item: TodoItem): { date: string; time: string } {
  const d = parseIso(item.due);
  return d ? { date: localDateStr(d), time: item.due_has_time ? hhmm(d) : "" } : { date: "", time: "" };
}

export function snoozeInputValue(item: TodoItem, now = new Date()): string {
  const d = parseIso(item.snooze);
  return !d || d.getTime() <= now.getTime() ? snoozePreset("tomorrow", now) : `${localDateStr(d)}T${hhmm(d)}`;
}

export function shortText(text: string, max = 28): string {
  const plain = text.replace(/\*\*([^*]+)\*\*/g, "$1").replace(/`([^`]+)`/g, "$1").replace(/\s+/g, " ").trim();
  return plain.length > max ? `${plain.slice(0, max - 1)}…` : plain;
}
