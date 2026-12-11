import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, LayoutGroup, motion } from "motion/react";
import { Bell, Check, Clock, Loader2, X } from "lucide-react";
import { ApiError, briefDecision } from "../api";
import { zenoReaction } from "../configBus";
import type { BriefData, BriefDecision, DomainId, TodoItem } from "../types";
import { DOM_CLS, domStyle, useDomains } from "../domains";
import { useT, type Messages } from "../i18n";
import { buildDetailSections, buildQueue, cleanBriefHeading, type BriefEntity } from "../utils/cockpit";
import { errMsg } from "../utils/common";
import { SPRING_LAYOUT, SPRING_POP } from "../utils/motion";
import { stripMarkdownToPlain } from "../utils/richText";
import { dueDeadline, formatWhen, isOverdueOpen, isSnoozedNow } from "../utils/todoMeta";
import { todoConflictMsg, todoKey, useTodoActions, type ReplaceTodosFn, type ToastFn } from "../utils/useTodoActions";
import { Button, Popover, PopoverContent, PopoverTrigger, Tooltip } from "./ui";

const MIN_MS = 60_000, HOUR_MS = 60 * MIN_MS, DAY_MS = 24 * HOUR_MS;
interface Entry { item: TodoItem; deadline: number; }
type Tone = "overdue" | "soon" | "normal";

const TONE_CLS: Record<Tone, string> = { overdue: "text-rose-600", soon: "font-medium text-amber-700", normal: "text-stone-400" };
type ReminderMsgs = Messages["shell"]["reminders"];
const TRIAGE_BTNS: Array<[BriefDecision, "ghost" | "danger-ghost" | "primary", typeof Check, "later" | "reject" | "approve"]> = [
  ["later", "ghost", Clock, "later"], ["rejected", "danger-ghost", X, "reject"], ["approved", "primary", Check, "approve"],
];
const triageToast = (m: ReminderMsgs, decision: BriefDecision, hasTodo: boolean): string => ({
  approved: hasTodo ? m.toast.approved : m.toast.approvedNoTodo,
  rejected: hasTodo ? m.toast.rejected : m.toast.rejectedNoTodo,
  later: hasTodo ? m.toast.later : m.toast.laterNoTodo,
})[decision];

const durationLabel = (m: ReminderMsgs, ms: number) =>
  ms < HOUR_MS ? m.minutes(Math.max(1, Math.round(ms / MIN_MS))) : ms < DAY_MS ? m.hours(Math.round(ms / HOUR_MS)) : m.days(Math.round(ms / DAY_MS));
const relative = (m: ReminderMsgs, dl: number, now: number) => (dl >= now ? m.inFuture(durationLabel(m, dl - now)) : m.overdueBy(durationLabel(m, now - dl)));
const isStartingSoon = ({ item, deadline }: Entry, now: number) => item.due_has_time && deadline - now <= HOUR_MS;

export function ReminderBell({ brief, todos, onChanged, onToast, onTodosReplaced, className = "" }: {
  brief?: BriefData; todos: Record<DomainId, TodoItem[]> | undefined; onChanged: () => void;
  onToast: ToastFn; onTodosReplaced?: ReplaceTodosFn; className?: string;
}) {
  const domains = useDomains();
  const t = useT();
  const m = t.shell.reminders;
  const [now, setNow] = useState(() => Date.now());
  const [open, setOpen] = useState(false);
  const [localDecisions, setLocalDecisions] = useState<Record<string, BriefDecision>>({});
  const [busyTriageKey, setBusyTriageKey] = useState("");
  const todoActions = useTodoActions({ onChanged, onToast, onTodosReplaced });

  useEffect(() => { const timer = window.setInterval(() => setNow(Date.now()), 30_000); return () => window.clearInterval(timer); }, []);
  useEffect(() => { setLocalDecisions({}); }, [brief?.date]);

  const pendingTriage = useMemo(
    () => (brief && todos ? buildQueue(brief, todos, "all", domains.ids, localDecisions, null, new Date(now)).pendingBrief : []),
    [brief, todos, domains.ids, localDecisions, now],
  );

  const { upcoming, overdue } = useMemo(() => {
    const nowDate = new Date(now), up: Entry[] = [], late: Entry[] = [];
    for (const id of domains.ids) {
      for (const item of todos?.[id] ?? []) {
        if (item.done || item.rejected || isSnoozedNow(item, nowDate)) continue;
        const deadline = dueDeadline(item)?.getTime();
        if (deadline === undefined) continue;
        if (isOverdueOpen(item, nowDate)) late.push({ item, deadline });
        else if (deadline - now <= DAY_MS) up.push({ item, deadline });
      }
    }
    up.sort((a, b) => a.deadline - b.deadline);
    late.sort((a, b) => b.deadline - a.deadline);
    return { upcoming: up, overdue: late };
  }, [todos, domains.ids, now]);

  async function decideTriage({ item }: BriefEntity, decision: BriefDecision) {
    if (!item.domain || !brief?.date || !item.key) { onToast(!item.domain ? m.noDomain : m.noDate); return; }
    setBusyTriageKey(item.key);
    try {
      const res = await briefDecision({ date: brief.date, key: item.key, decision });
      setLocalDecisions((prev) => ({ ...prev, [item.key]: decision }));
      if (decision === "approved") zenoReaction.emit(pendingTriage.length <= 1 ? "happy_orbit" : "wink");
      onToast(triageToast(m, decision, Boolean(res.todo)));
      onChanged();
    } catch (err) {
      if (err instanceof ApiError && err.status === 409) { onToast(todoConflictMsg()); onChanged(); }
      else onToast(errMsg(err, m.decideFailed));
    } finally { setBusyTriageKey(""); }
  }

  const freshOverdue = overdue.filter((e) => now - e.deadline <= DAY_MS).length;
  const badge = pendingTriage.length + upcoming.filter((e) => isStartingSoon(e, now)).length + freshOverdue;
  const total = pendingTriage.length + upcoming.length + overdue.length;

  const [ringNonce, setRingNonce] = useState(0);
  const prevBadgeRef = useRef(badge);
  const lastRingAtRef = useRef(0);
  const triggerRing = () => {
    const ts = Date.now();
    if (ts - lastRingAtRef.current < 900) return;
    lastRingAtRef.current = ts;
    setRingNonce((n) => n + 1);
  };
  useEffect(() => {
    if (badge > prevBadgeRef.current) triggerRing();
    prevBadgeRef.current = badge;
  }, [badge]);

  const renderRow = ({ item, deadline }: Entry, tone: Tone) => (
    <motion.li key={todoKey(item)} layout="position" transition={SPRING_LAYOUT} style={domStyle(domains.colorOf(item.domain))} className="group flex items-start gap-2.5 rounded-lg px-2 py-1.5 transition hover:bg-stone-50">
      <Tooltip content={m.markDone}><button type="button" disabled={todoActions.busyKey === todoKey(item)} onClick={() => void todoActions.toggle(item)} aria-label={m.markDone} className="mt-0.5 flex size-4 shrink-0 items-center justify-center rounded border border-stone-300 bg-white text-transparent transition hover:border-emerald-500 hover:text-emerald-600 active:scale-90 disabled:opacity-50">
        <Check className="size-3" />
      </button></Tooltip>
      <div className="min-w-0 flex-1">
        <div className="line-clamp-2 text-[13px] leading-5 text-stone-800">{stripMarkdownToPlain(item.text)}</div>
        <div className="mt-0.5 flex items-center gap-1.5 text-xs text-stone-500">
          <span className={`size-1.5 shrink-0 rounded-full ${DOM_CLS.dot}`} /><span className={DOM_CLS.text}>{domains.shortOf(item.domain)}</span><span>·</span>
          <span className="tabular-nums">{formatWhen(item.due, item.due_has_time, new Date(now))}</span>
        </div>
      </div>
      <span className={`shrink-0 pt-0.5 text-xs tabular-nums ${TONE_CLS[tone]}`}>{relative(m, deadline, now)}</span>
    </motion.li>
  );

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          onMouseEnter={() => { if (badge > 0 && !open) triggerRing(); }}
          aria-label={badge > 0 ? m.ariaWithCount(badge) : m.title}
          className={`relative inline-flex size-7 items-center justify-center rounded-lg text-stone-600 transition hover:bg-stone-900/[0.05] hover:text-stone-900 active:scale-95 data-[state=open]:bg-stone-900/[0.06] ${className}`}
        >
          <Bell key={ringNonce} className={`h-4 w-4 ${ringNonce > 0 ? "zeno-bell-ring" : ""}`} />
          <AnimatePresence mode="popLayout">
            {badge > 0 && (
              <motion.span
                key={badge}
                initial={{ scale: 0.55, opacity: 0 }}
                animate={{ scale: 1, opacity: 1 }}
                exit={{ scale: 0.5, opacity: 0 }}
                transition={SPRING_POP}
                className={`absolute -top-0.5 -right-0.5 flex h-4 min-w-4 items-center justify-center rounded-full px-1 text-[10px] font-semibold text-white tabular-nums ring-2 ring-[#f8f7f4] ${freshOverdue > 0 ? "bg-rose-500" : "bg-amber-500"}`}
              >
                {badge}
              </motion.span>
            )}
          </AnimatePresence>
        </button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-[410px] max-w-[calc(100vw-2rem)] p-0">
        <div className="flex items-center justify-between border-b border-stone-200/80 px-3.5 py-2.5">
          <span className="text-sm font-semibold text-stone-900">{m.title}</span>
          <span className="text-xs tabular-nums text-stone-500">{total > 0 ? t.common.items(total) : ""}</span>
        </div>
        <LayoutGroup id="reminder-bell-list">
        <div className="max-h-[460px] space-y-3 overflow-y-auto px-1.5 py-2">
          {total === 0 && <div className="px-2 py-6 text-center text-xs text-stone-500">{m.empty}</div>}
          {pendingTriage.length > 0 && (
            <section>
              <div className="px-2 pb-1 text-xs font-medium text-amber-700">{m.pendingTriage(pendingTriage.length)}</div>
              <ul className="space-y-1">
                {pendingTriage.map((entity) => {
                  const { item } = entity, sections = buildDetailSections(item.bullets ?? [], []), hint = sections.advice[0] || sections.background[0], domId = item.domain ?? "";
                  return (
                    <motion.li key={entity.key} layout="position" transition={SPRING_LAYOUT} style={domId ? domStyle(domains.colorOf(domId)) : undefined} className="space-y-1.5 rounded-lg px-2 py-2 transition hover:bg-stone-50">
                      <div className="min-w-0">
                        <div className="line-clamp-2 text-[13px] font-medium leading-5 text-stone-800">
                          {item.priority && <span className="mr-1.5 rounded-md bg-stone-100 px-1.5 py-0.5 text-xs font-semibold leading-4 text-stone-500">{item.priority}</span>}
                          {stripMarkdownToPlain(cleanBriefHeading(item.title))}
                        </div>
                        {hint && <p className="mt-0.5 line-clamp-2 text-xs leading-relaxed text-stone-500">{stripMarkdownToPlain(hint)}</p>}
                      </div>
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-1.5 text-xs text-stone-500">
                          {domId && (<><span className={`size-1.5 shrink-0 rounded-full ${DOM_CLS.dot}`} /><span className={`truncate ${DOM_CLS.text}`}>{domains.shortOf(domId)}</span></>)}
                        </div>
                        <div className="flex shrink-0 items-center gap-1">
                          {busyTriageKey === item.key && <Loader2 className="h-3.5 w-3.5 animate-spin text-stone-400" />}
                          {TRIAGE_BTNS.map(([dec, variant, Icon, label]) => (
                            <Button key={dec} variant={variant} size="xs" disabled={Boolean(busyTriageKey)} onClick={() => void decideTriage(entity, dec)}><Icon className="h-3 w-3" />{m[label]}</Button>
                          ))}
                        </div>
                      </div>
                    </motion.li>
                  );
                })}
              </ul>
            </section>
          )}
          {upcoming.length > 0 && (
            <section className={pendingTriage.length > 0 ? "border-t border-stone-100 pt-2" : undefined}>
              <div className="px-2 pb-1 text-xs font-medium text-stone-500">{m.upcoming}</div>
              <ul>{upcoming.map((e) => renderRow(e, isStartingSoon(e, now) ? "soon" : "normal"))}</ul>
            </section>
          )}
          {overdue.length > 0 && (
            <section className={pendingTriage.length > 0 || upcoming.length > 0 ? "border-t border-stone-100 pt-2" : undefined}>
              <div className="px-2 pb-1 text-xs font-medium text-rose-600">{m.overdue}</div>
              <ul>{overdue.map((e) => renderRow(e, "overdue"))}</ul>
            </section>
          )}
        </div>
        </LayoutGroup>
      </PopoverContent>
    </Popover>
  );
}
