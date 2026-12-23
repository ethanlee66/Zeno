import { tr } from "../i18n";
import type { TodoItem, TodoWorkbenchSummary } from "../types";
import { hasUnseenReply } from "./replySeen";

export type DueState = "overdue" | "soon" | "normal";
export type AttentionKind = "overdue" | "today" | "action";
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

export function formatAbsolute(iso: string | null | undefined, hasTime: boolean): string {
  const d = parseIso(iso);
  return !d ? (iso || "") : hasTime ? `${localDateStr(d)} ${hhmm(d)}` : localDateStr(d);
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

/** What the queue says about a to-do's last session: running, failed, or finished with a reply not looked at yet.
 *  Stopped sessions, seen replies and turns that ended without a reply (`idle`) say nothing. */
export function sessionSignal(item: TodoItem, wb?: TodoWorkbenchSummary | null): "running" | "failed" | "reply" | null {
  const status = (wb?.session_status ?? "").toLowerCase();
  if (item.done || !wb) return null;
  if (RUNNING_STATUSES.has(status) || wb.proposal_status === "executing") return "running";
  if (status === "failed" || status === "error" || wb.proposal_status === "failed") return "failed";
  return hasUnseenReply(item, wb) ? "reply" : null;
}

export const matchesAttention = (
  item: TodoItem,
  kind: AttentionKind,
  now = new Date(),
  wb?: TodoWorkbenchSummary | null,
): boolean => {
  if (kind === "overdue") return isOverdueOpen(item, now);
  if (kind === "today") return isDueTodayOpen(item, now);
  if (item.done || isSnoozedNow(item, now)) return false;
  const signal = sessionSignal(item, wb);
  return Boolean(item.awaiting_confirmation) || (wb?.open_draft_count ?? 0) > 0 || signal === "failed" || signal === "reply";
};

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
