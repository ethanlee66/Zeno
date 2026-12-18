import { useEffect, useState, type ReactNode } from "react";
import { motion } from "motion/react";
import { AlarmClock, AlertCircle, Check, ChevronRight, FolderGit2, Inbox, Plus, Settings2, Terminal, X } from "lucide-react";
import { settingsSectionRequest } from "../configBus";
import { DOM_CLS, domainBadgeInfo, domStyle, useDomains } from "../domains";
import type { DomainId, TodoItem } from "../types";
import { tr, useT } from "../i18n";
import { extractCardSource, parseRowDisplay, rowTitle, type Segment } from "../utils/cockpit";
import { SPRING_LAYOUT, SPRING_SNAPPY } from "../utils/motion";
import { dueState, formatWhen } from "../utils/todoMeta";
import type { QueueEntity } from "./DetailPane";
import { ZenoLogo } from "./ZenoLogo";
import { Checkbox, Kbd, Tooltip } from "./ui";

export type RowFx = { kind: "done" | "snooze"; stage: "mark" | "leave" };

interface RightTimeMeta { text: string; pill?: "overdue" | "soon"; cls?: string; isSnooze?: boolean; }

function todoLine1Time(t: TodoItem, now: Date, segment: Segment): RightTimeMeta | null {
  const ts = tr().todos.status;
  if (segment === "done") return t.rejected ? { text: ts.rejected, cls: "text-rose-500" } : { text: ts.done, cls: "text-emerald-600" };
  if (segment === "snoozed" && t.snooze) return { text: formatWhen(t.snooze, true, now), isSnooze: true, cls: "text-stone-400" };
  if (!t.due) return null;
  const st = dueState(t, now);
  const label = formatWhen(t.due, t.due_has_time, now);
  return st === "overdue" ? { text: tr().todos.cockpit.overduePrefix(label), pill: "overdue" } : st === "soon" ? { text: label, pill: "soon" } : { text: label, cls: "text-stone-400" };
}

function CardTimeInline({ meta }: { meta: RightTimeMeta | null }) {
  if (!meta) return null;
  if (meta.pill) return <span className={`shrink-0 whitespace-nowrap font-medium tabular-nums ${meta.pill === "overdue" ? "text-rose-600" : "text-amber-600"}`}>{meta.text}</span>;
  return (
    <span className={`inline-flex shrink-0 items-center gap-1 whitespace-nowrap tabular-nums ${meta.cls ?? "text-stone-500"}`}>
      {meta.isSnooze && <AlarmClock className="h-3 w-3 shrink-0" />}<span>{meta.isSnooze ? tr().todos.cockpit.wakeAt(meta.text) : meta.text}</span>
    </span>
  );
}

const ACCENT_DOT: Record<"amber" | "emerald" | "violet", string> = { amber: "bg-brand", emerald: "bg-emerald-500", violet: "bg-ai-ink" };

export function QueueSection({ title, count, accent, bodyClassName = "pt-1", children }: {
  title: string; count: number; accent?: keyof typeof ACCENT_DOT; bodyClassName?: string; children: ReactNode;
}) {
  return (
    <div>
      <div className="sticky top-0 z-10 -mx-3.5 flex items-center justify-between bg-subtle/92 px-4 py-1.5 backdrop-blur-md">
        <span className="inline-flex items-center gap-1.5 text-xs font-medium text-stone-500">
          <span className={`h-1.5 w-1.5 rounded-full ${accent ? ACCENT_DOT[accent] : "bg-stone-400"}`} />
          <span>{title}</span>
        </span>
        <span className="text-xs tabular-nums text-stone-400">{count}</span>
      </div>
      <div className={bodyClassName}>{children}</div>
    </div>
  );
}

export const EmptyLine = ({ text }: { text: string }) => <div className="px-4 py-8 text-center text-xs text-stone-400">{text}</div>;
const CircleIcon = ({ cls, children }: { cls: string; children: ReactNode }) => <span className={`flex h-5 w-5 items-center justify-center rounded-full ${cls}`}>{children}</span>;

export function FirstStepsEmpty({ onOpenQuickAdd }: { onOpenQuickAdd: () => void }) {
  const te = useT().onboarding.empty;
  const step = "flex w-full items-center gap-2.5 rounded-xl border border-border-subtle bg-white px-3 py-2.5 text-left text-xs text-stone-600 shadow-2xs";
  return (
    <div className="zeno-stagger-up mx-auto flex max-w-sm flex-col items-center gap-3 px-4 py-12 text-center">
      <ZenoLogo size={40} initialReaction="curious" />
      <div className="space-y-0.5">
        <p className="text-sm font-semibold tracking-tight text-stone-800">{te.title}</p>
        <p className="text-xs leading-relaxed text-stone-400">{te.body}</p>
      </div>
      <div className="w-full space-y-1.5">
        <button type="button" onClick={onOpenQuickAdd} className={`${step} transition hover:border-border-strong hover:text-stone-900`}>
          <Plus className="h-3.5 w-3.5 shrink-0 text-stone-400" /><span className="min-w-0 flex-1">{te.quickAdd}</span><Kbd>N</Kbd>
        </button>
        <div className={step}>
          <Inbox className="h-3.5 w-3.5 shrink-0 text-stone-400" />
          <span className="min-w-0 flex-1">{te.dropFile} <code className="rounded bg-pill px-1 py-0.5 font-mono text-xs text-stone-700">inbox/wechat/queue/</code>{te.dropFileSuffix}</span>
        </div>
        <button type="button" onClick={() => settingsSectionRequest.emit("domains")} className={`${step} transition hover:border-border-strong hover:text-stone-900`}>
          <Settings2 className="h-3.5 w-3.5 shrink-0 text-stone-400" /><span className="min-w-0 flex-1">{te.configure}</span><ChevronRight className="h-3.5 w-3.5 shrink-0 text-stone-300" />
        </button>
      </div>
    </div>
  );
}

export function InboxZeroCelebration({ scoped }: { scoped: boolean }) {
  const tc = useT().todos.cockpit;
  const [poke, setPoke] = useState(0);
  const [hovered, setHovered] = useState(false);
  return (
    <div className="zeno-stagger-up flex flex-col items-center justify-center gap-2.5 px-6 py-14 text-center">
      <button
        type="button"
        onClick={() => setPoke((n) => n + 1)}
        onMouseEnter={() => setHovered(true)}
        onMouseLeave={() => setHovered(false)}
        aria-label={tc.inboxZero}
        className="relative flex items-center justify-center rounded-2xl p-1.5 transition active:scale-[0.95]"
      >
        <span aria-hidden="true" className="zeno-brand-glow pointer-events-none absolute -inset-2 rounded-full" />
        <ZenoLogo size={46} hovered={hovered} pokeSignal={poke} initialReaction="happy_orbit" className="relative" />
      </button>
      <div className="space-y-0.5">
        <p className="text-sm font-semibold tracking-tight text-stone-800">{scoped ? tc.scopeZero : tc.inboxZero}</p>
        <p className="text-xs text-stone-400">{tc.zeroHint}</p>
      </div>
    </div>
  );
}

function PriorityPill({ prio }: { prio?: string }) {
  if (!prio) return null;
  const cls = prio === "P0" ? "bg-rose-50 text-rose-600 font-semibold" : prio === "P1" ? "bg-amber-50 text-amber-700 font-semibold" : "bg-pill text-stone-500 font-medium";
  return <span className={`shrink-0 rounded-full px-2 py-0.5 text-xs leading-4 ${cls}`}>{prio}</span>;
}

function DomainInline({ domain }: { domain: DomainId | null }) {
  const info = domainBadgeInfo(useDomains(), domain);
  return (
    <span className={`inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-xs font-medium leading-4 ${info.id ? DOM_CLS.chip : "bg-pill text-stone-500"}`} style={info.id ? domStyle(info.color) : undefined}>
      <span className={`h-1.5 w-1.5 rounded-full ${info.id ? DOM_CLS.dot : "bg-stone-400"}`} /><span>{info.label}</span>
    </span>
  );
}

export function QueueRow({ e, now, segment, selected, showDomain, showPriority, busy, onToggle, onSelect, codeMerged, fx, layoutId, selectionRingId }: {
  e: QueueEntity; now: Date; segment: Segment; selected: boolean;
  showDomain: boolean; showPriority: boolean; busy: boolean; onToggle?: () => void; onSelect: (key: string) => void; codeMerged?: boolean; fx?: RowFx; layoutId?: string; selectionRingId?: string;
}) {
  const domains = useDomains();
  const tt = useT().todos;
  const ts = tt.status;
  const isDoneFx = fx?.kind === "done";
  const isLeaving = fx?.stage === "leave";
  const [prevSelected, setPrevSelected] = useState(selected);
  const [ringGliding, setRingGliding] = useState(false);
  if (selected !== prevSelected) {
    setPrevSelected(selected);
    setRingGliding(selected);
  }
  useEffect(() => {
    if (!ringGliding) return;
    const t = window.setTimeout(() => setRingGliding(false), 320);
    return () => window.clearTimeout(t);
  }, [ringGliding]);
  let accentColor: string; let mutedBar = false; let dim = false; let done = false;
  let title = ""; let meta: ReactNode = null; let rightSlot: ReactNode = null;

  if (e.kind === "proposal") {
    const { proposal: p, todo } = e;
    const isExecuted = p.status === "executed";
    const isFailed = p.status === "failed";
    const isRejected = p.status === "rejected" || p.status === "expired";
    accentColor = domains.colorOf(p.domain); mutedBar = isRejected; dim = isExecuted || isRejected; done = isRejected;
    title = rowTitle(p.payload.title);
    const st = p.status === "executing" ? { text: ts.creating, cls: "text-ai-ink" }
      : isExecuted && p.session_active ? { text: ts.sessionRunning, cls: "text-ai-ink" }
      : isExecuted ? { text: ts.created, cls: "text-emerald-600" }
      : isFailed ? { text: ts.createFailed, cls: "text-rose-600" }
      : isRejected ? { text: p.status === "expired" ? ts.expired : ts.cancelled, cls: "text-stone-400" } : null;
    rightSlot = isExecuted ? <CircleIcon cls="bg-emerald-50 text-emerald-600"><Check className="h-3 w-3 stroke-[2.5]" /></CircleIcon>
      : isFailed ? <CircleIcon cls="bg-rose-50 text-rose-500"><AlertCircle className="h-3 w-3" /></CircleIcon>
      : isRejected ? <CircleIcon cls="bg-pill text-stone-400"><X className="h-3 w-3 stroke-[2.5]" /></CircleIcon>
      : <CircleIcon cls="bg-ai-tint text-ai-ink"><Terminal className="h-3 w-3" /></CircleIcon>;
    meta = (
      <>
        <CardTimeInline meta={todo?.due ? todoLine1Time(todo, now, "queue") : null} />
        {p.payload.repo_name && <span className="inline-flex min-w-0 max-w-[160px] items-center gap-1 truncate text-stone-500"><FolderGit2 className="h-3 w-3 shrink-0 text-stone-400" /><span className="truncate">{p.payload.repo_name}</span></span>}
        {st && <span className={`shrink-0 font-medium ${st.cls}`}>{st.text}</span>}
        {showDomain && <DomainInline domain={p.domain} />}
        {showPriority && todo?.priority && <PriorityPill prio={todo.priority} />}
        {p.created_by === "auto_triage" && !isRejected && <span className="shrink-0 text-xs font-medium text-ai-ink">{ts.autoDrafted}</span>}
      </>
    );
  } else {
    const t = e.todo;
    const parsed = parseRowDisplay(t.text);
    title = parsed.title;
    const timeMeta = todoLine1Time(t, now, segment);
    const source = extractCardSource(t.details, t.source_ids ?? [], parsed.context);
    const prio = t.priority;
    const showNew = !t.done && t.is_new;
    const showMerged = Boolean(codeMerged && !t.done);

    accentColor = domains.colorOf(t.domain);
    done = t.done || isDoneFx; dim = done;
    mutedBar = t.done || t.rejected || isDoneFx;

    if (onToggle) {
      rightSlot = <Checkbox shape="circle" checked={t.done || isDoneFx} onCheckedChange={onToggle} color={accentColor} disabled={busy && !isDoneFx} className={isDoneFx ? "pointer-events-none" : undefined} stopPropagation aria-label={t.done ? tt.cockpit.markUndone : tt.cockpit.markDone} />;
    }

    if (timeMeta || source.label || (!source.coversContext && parsed.context) || showDomain || (showPriority && prio) || showNew || showMerged) {
      meta = (
        <>
          <CardTimeInline meta={timeMeta} />
          {source.label && <span className="min-w-0 max-w-[180px] truncate text-stone-400">{source.label}</span>}
          {!source.coversContext && parsed.context && <span className="min-w-0 max-w-[150px] truncate text-stone-400">{parsed.context}</span>}
          {showDomain && <DomainInline domain={t.domain} />}
          {showPriority && <PriorityPill prio={prio} />}
          {showNew && <span className="shrink-0 text-xs font-semibold text-brand-ink">{tt.cockpit.new}</span>}
          {showMerged && <Tooltip content={tt.cockpit.mergedTip}><span className="shrink-0 cursor-default text-xs font-medium text-emerald-600">{tt.cockpit.merged}</span></Tooltip>}
        </>
      );
    }
  }

  const leaveTransform = !isLeaving ? ""
    : fx?.kind === "snooze" ? "translate-x-4 opacity-0"
    : "translate-x-2 scale-[0.985] opacity-0";

  const rowZ = isLeaving ? "z-0" : selected ? (ringGliding ? "z-[15]" : "z-[5]") : "z-0";

  return (
    <motion.div
      layout={isLeaving ? false : "position"}
      layoutId={isLeaving ? undefined : layoutId}
      transition={SPRING_LAYOUT}
      className={`relative grid transition-[grid-template-rows,opacity,margin] duration-[190ms] ease-[cubic-bezier(0.23,1,0.32,1)] motion-reduce:transition-none ${rowZ} ${isLeaving ? "pointer-events-none mb-0 grid-rows-[0fr] opacity-0" : "zeno-queue-row-wrap grid-rows-[1fr] opacity-100"}`}
    >
      <div className={isLeaving ? "min-h-0 overflow-hidden" : "min-h-0"}>
        <div
          data-key={e.key} onClick={() => onSelect(e.key)} style={domStyle(accentColor)}
          className={`zeno-queue-card group relative cursor-pointer scroll-my-12 rounded-xl text-left transition-[background-color,box-shadow,transform,opacity] duration-150 ease-out ${leaveTransform} ${
            dim ? "bg-white/75 hover:bg-white/95" : "bg-white"
          } ${
            selected ? "" : "shadow-card-subtle hover:shadow-card-hover"
          }`}
        >
          {selected && !isLeaving && (
            <motion.span
              layoutId={selectionRingId}
              transition={SPRING_SNAPPY}
              onLayoutAnimationComplete={() => setRingGliding(false)}
              aria-hidden="true"
              className="zeno-selection-ring pointer-events-none absolute inset-0 z-20 rounded-xl"
            />
          )}
          <div className={`relative z-10 flex items-start gap-2.5 transition-opacity duration-150 ${dim ? "opacity-75 group-hover:opacity-100" : ""}`}>
            <div className="flex min-w-0 flex-1 items-stretch gap-2.5">
              <span aria-hidden="true" className={`my-[3px] shrink-0 rounded-full transition-all duration-200 ${selected ? "w-[3.5px]" : "w-[3px]"} ${mutedBar ? "bg-stone-300" : DOM_CLS.dot}`} />
              <div className="min-w-0 flex-1">
                <div className={`zeno-queue-title line-clamp-2 text-sm leading-[1.45] tracking-[-0.01em] transition-colors duration-150 ${done ? "font-normal text-stone-400 line-through" : "font-medium text-stone-900"}`}>{title}</div>
                {meta && <div className="zeno-queue-meta flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs leading-[1.35] text-stone-400">{meta}</div>}
              </div>
            </div>
            {rightSlot && <div className="mt-0.5 shrink-0">{rightSlot}</div>}
          </div>
        </div>
      </div>
    </motion.div>
  );
}
