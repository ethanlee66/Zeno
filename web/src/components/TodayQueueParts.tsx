import { memo, useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { motion, useInView } from "motion/react";
import { AlarmClock, ChevronRight, Inbox, MessageSquareText, Paperclip, Plus, Settings2 } from "lucide-react";
import { conversationalSetupRequest, settingsSectionRequest, zenoReaction } from "../configBus";
import { DOM_CLS, domainBadgeInfo, domStyle, useDomains } from "../domains";
import type { DomainId, TodoItem, TodoWorkbenchSummary } from "../types";
import { tr, useT } from "../i18n";
import { extractCardSource, parseRowDisplay, type CardSourceInfo, type Segment, type TodoEntity } from "../utils/cockpit";
import { SPRING_LAYOUT, SPRING_SNAPPY } from "../utils/motion";
import { isFreshReply, markReplyAnnounced, useDocumentVisible } from "../utils/replySeen";
import { sameTag } from "../utils/tags";
import { dueState, formatWhen, sessionSignal } from "../utils/todoMeta";
import { SourceIcon } from "./SourceIcon";
import { ZenoLogo } from "./ZenoLogo";
import { Checkbox, Kbd, RunningSpinner, Tooltip, UnseenDot } from "./ui";

export type RowFx = { kind: "done" | "snooze"; stage: "mark" | "leave" };

interface RightTimeMeta {
  text: string;
  pill?: "overdue" | "soon";
  cls?: string;
  isSnooze?: boolean;
  tooltip?: string;
}

function formatSourceAge(rawDate: string | undefined, now: Date): string {
  if (!rawDate) return "";
  if (/^\d{4}-\d{2}-\d{2}$/.test(rawDate)) return formatWhen(rawDate, false, now);
  return rawDate;
}

function todoLine1Time(t: TodoItem, now: Date, segment: Segment, sourceDate?: string): RightTimeMeta | null {
  const ts = tr().todos.status;
  const tc = tr().todos.cockpit;
  if (segment === "done") return t.rejected ? { text: ts.rejected, cls: "text-rose-500" } : null;
  if (segment === "snoozed" && t.snooze) return { text: formatWhen(t.snooze, true, now), isSnooze: true, cls: "text-stone-400" };
  if (!t.due) {
    const age = segment === "queue" ? formatSourceAge(sourceDate, now) : "";
    return age ? { text: age, cls: "text-stone-400/80", tooltip: tc.sourceDateTip(age) } : null;
  }
  const st = dueState(t, now);
  const label = formatWhen(t.due, t.due_has_time, now);
  return st === "overdue"
    ? { text: label, pill: "overdue", tooltip: tc.overduePrefix(label) }
    : st === "soon"
      ? { text: label, pill: "soon" }
      : { text: label, cls: "text-stone-400" };
}

function CardTimeInline({ meta }: { meta: RightTimeMeta | null }) {
  if (!meta) return null;
  if (meta.pill === "overdue") {
    const node = (
      <span className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap font-medium tabular-nums text-rose-600">
        <AlarmClock className="h-3 w-3 shrink-0" aria-hidden="true" />
        <span>{meta.text}</span>
      </span>
    );
    return meta.tooltip ? <Tooltip content={meta.tooltip}>{node}</Tooltip> : node;
  }
  if (meta.pill === "soon") {
    return <span className="shrink-0 whitespace-nowrap font-medium tabular-nums text-amber-600">{meta.text}</span>;
  }
  const node = (
    <span className={`inline-flex shrink-0 items-center gap-1 whitespace-nowrap tabular-nums ${meta.cls ?? "text-stone-500"}`}>
      {meta.isSnooze && <AlarmClock className="h-3 w-3 shrink-0" aria-hidden="true" />}
      <span>{meta.isSnooze ? tr().todos.cockpit.wakeAt(meta.text) : meta.text}</span>
    </span>
  );
  return meta.tooltip ? <Tooltip content={meta.tooltip}>{node}</Tooltip> : node;
}

const ACCENT_DOT: Record<"emerald" | "violet", string> = { emerald: "bg-emerald-500", violet: "bg-ai-ink" };

export function QueueSection({ title, count, accent, dotClassName, dotStyle, children }: {
  title: string; count: number; accent?: keyof typeof ACCENT_DOT; dotClassName?: string; dotStyle?: CSSProperties; children: ReactNode;
}) {
  return (
    <div>
      <div className="sticky top-0 z-10 -mx-3.5 flex items-center justify-between bg-subtle/92 px-4 py-1.5 backdrop-blur-md">
        <span className="inline-flex items-center gap-1.5 text-xs font-medium text-stone-500">
          <span
            className={`h-1.5 w-1.5 rounded-full ${dotClassName ?? (accent ? ACCENT_DOT[accent] : "bg-stone-400")}`}
            style={dotStyle}
          />
          <span>{title}</span>
        </span>
        <span className="text-xs tabular-nums text-stone-400">{count}</span>
      </div>
      <div className="pt-1">{children}</div>
    </div>
  );
}

export const EmptyLine = ({ text }: { text: string }) => <div className="px-4 py-8 text-center text-xs text-stone-400">{text}</div>;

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
        <button type="button" onClick={() => conversationalSetupRequest.emit(undefined)} className={`${step} transition hover:border-brand/50 hover:text-stone-900`}>
          <MessageSquareText className="h-3.5 w-3.5 shrink-0 text-brand" /><span className="min-w-0 flex-1 font-medium text-stone-800">{te.chatSetup}</span><ChevronRight className="h-3.5 w-3.5 shrink-0 text-stone-300" />
        </button>
        <button type="button" onClick={onOpenQuickAdd} className={`${step} transition hover:border-border-strong hover:text-stone-900`}>
          <Plus className="h-3.5 w-3.5 shrink-0 text-stone-400" /><span className="min-w-0 flex-1">{te.quickAdd}</span><Kbd>N</Kbd>
        </button>
        <div className={step}>
          <Inbox className="h-3.5 w-3.5 shrink-0 text-stone-400" />
          <span className="min-w-0 flex-1">{te.dropFile} <code className="rounded bg-pill px-1 py-0.5 font-mono text-xs text-stone-700">inbox/wechat/queue/</code>{te.dropFileSuffix}</span>
        </div>
        <button type="button" onClick={() => settingsSectionRequest.emit("sources")} className={`${step} transition hover:border-border-strong hover:text-stone-900`}>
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

function CardSourceInline({ source, fallbackText }: { source: CardSourceInfo; fallbackText?: string }) {
  if (!source.label) {
    return fallbackText ? <span className="min-w-0 truncate text-stone-400" title={fallbackText}>{fallbackText}</span> : null;
  }
  if (!source.channel) {
    return <span className="min-w-0 truncate text-stone-400" title={source.label}>{source.label}</span>;
  }
  const text = source.peer || source.channelLabel;
  return (
    <span className="flex min-w-0 max-w-full items-center gap-1.5 overflow-hidden text-stone-400">
      <Tooltip content={source.channelLabel} disabled={!source.peer || !source.channelLabel}>
        <span className="inline-flex shrink-0 items-center" aria-label={source.channelLabel || undefined}>
          <SourceIcon source={source.channel} size={14} />
        </span>
      </Tooltip>
      {text && <span className="min-w-0 truncate" title={text}>{text}</span>}
    </span>
  );
}

function PriorityPill({ prio }: { prio?: string }) {
  if (prio !== "P0" && prio !== "P1") return null;
  const cls = prio === "P0" ? "bg-rose-50 text-rose-600" : "bg-amber-50 text-amber-700";
  return <span className={`shrink-0 rounded-full px-1.5 py-0.5 text-2xs font-semibold leading-4 ${cls}`}>{prio}</span>;
}

/** Neutral `#tag` chip (inline after a todo title); clickable when `onClick` is given (toggles the tag filter). */
export function TagChip({ tag, active = false, onClick }: { tag: string; active?: boolean; onClick?: (tag: string) => void }) {
  const cls = `inline-block max-w-[10rem] shrink-0 truncate rounded-full px-1.5 align-middle text-2xs font-medium leading-4 transition ${
    active ? "bg-stone-800 text-white" : "bg-pill text-stone-500"
  }`;
  if (!onClick) return <span className={cls}>#{tag}</span>;
  return (
    <button type="button" aria-label={tr().todos.cockpit.tagChipTip(tag)} aria-pressed={active}
      onClick={(ev) => { ev.stopPropagation(); onClick(tag); }}
      className={`${cls} ${active ? "" : "hover:bg-pill-hover hover:text-stone-800"}`}>#{tag}</button>
  );
}

function DomainInline({ domain, muted }: { domain: DomainId | null; muted?: boolean }) {
  const info = domainBadgeInfo(useDomains(), domain);
  return (
    <span className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap text-stone-400">
      <span aria-hidden="true" className={`size-1.5 shrink-0 rounded-full ${muted ? "bg-stone-300" : DOM_CLS.dot}`} />
      <span>{info.label}</span>
    </span>
  );
}

/** The agent just finished: a green light crosses the card once, as soon as the card is on screen. */
function ReplyArrival({ onDone }: { onDone: () => void }) {
  const ref = useRef<HTMLSpanElement>(null);
  const inView = useInView(ref, { once: true, amount: 0.6 });
  return (
    <span
      ref={ref} aria-hidden="true" data-play={inView || undefined}
      onAnimationStart={(ev) => { if (ev.animationName === "zeno-reply-glow") zenoReaction.emit("wink"); }}
      onAnimationEnd={(ev) => { if (ev.animationName === "zeno-reply-glow") onDone(); }}
      className="zeno-reply-arrival pointer-events-none absolute inset-0 z-20 overflow-hidden rounded-xl"
    />
  );
}

/** Where the spinner was: the ring closes and a check is drawn in it. */
function ReplyCheck() {
  return (
    <span aria-hidden="true" className="relative inline-flex size-4 shrink-0 text-live-ink">
      <span className="zeno-check-ripple absolute inset-0 rounded-full border-[1.5px] border-current" />
      <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" className="size-full">
        <circle cx="8" cy="8" r="5.75" pathLength={1} transform="rotate(-90 8 8)" className="zeno-reply-ring" />
        <path d="M5.4 8.2L7.3 10.1L10.8 6.2" pathLength={1} className="zeno-reply-tick" />
      </svg>
    </span>
  );
}

export const QueueRow = memo(function QueueRow({ e, now, segment, selected, showDomain, showPriority, busy, onToggle, onToggleTodo, onSelect, codeMerged, workbench, fx, layoutId, animateLayout = true, selectionRingId, activeTag = null, onTag }: {
  e: TodoEntity; now: Date; segment: Segment; selected: boolean;
  showDomain: boolean; showPriority: boolean; busy: boolean; onToggle?: () => void; onToggleTodo?: (todo: TodoItem, key: string) => void; onSelect: (key: string) => void; codeMerged?: boolean; workbench?: TodoWorkbenchSummary | null; fx?: RowFx; layoutId?: string; animateLayout?: boolean; selectionRingId?: string;
  /** `#tag` chips: the active filter tag is highlighted; clicking a chip toggles the filter. */
  activeTag?: string | null; onTag?: (tag: string) => void;
}) {
  const domains = useDomains();
  const tt = useT().todos;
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

  const t = e.todo;
  const tags = t.tags ?? [];
  const parsed = parseRowDisplay(t.text_untagged ?? t.text);
  const title = parsed.title;
  const source = extractCardSource(t.details, t.source_ids ?? [], parsed.context);
  const timeMeta = todoLine1Time(t, now, segment, source.sourceDate);
  const prio = t.priority;
  const showUrgentPrio = showPriority && (prio === "P0" || prio === "P1");
  const showMerged = Boolean(codeMerged && !t.done);
  const hasOpenDraft = !t.done && (workbench?.open_draft_count ?? 0) > 0;
  const hasAttachments = Boolean(workbench?.has_attachments || source.mentionsAttachment);
  const signal = sessionSignal(t, workbench);
  const docVisible = useDocumentVisible();
  const arriving = docVisible && !t.done && signal !== "running" && isFreshReply(t, workbench);
  const unseenDot = signal === "reply" && !arriving ? <UnseenDot /> : null;

  const statusBadge: ReactNode = signal === "running" ? (
    <Tooltip content={tt.cockpit.badgeRunning}><RunningSpinner label={tt.cockpit.badgeRunning} className="text-ai-ink" /></Tooltip>
  ) : signal === "failed" ? (
    <span className="shrink-0 rounded-full bg-rose-50 px-2 py-0.5 text-2xs font-medium leading-4 text-rose-700">{tt.cockpit.badgeFailed}</span>
  ) : hasOpenDraft ? (
    <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-amber-50 px-2 py-0.5 text-2xs font-medium leading-4 text-amber-800">{unseenDot}{tt.cockpit.badgeDraft}</span>
  ) : signal === "reply" ? (
    <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-emerald-50 px-2 py-0.5 text-2xs font-medium leading-4 text-emerald-700">{unseenDot}{tt.cockpit.badgeReply}</span>
  ) : showMerged ? (
    <Tooltip content={tt.cockpit.mergedTip}>
      <span className="shrink-0 cursor-default rounded-full bg-emerald-50 px-2 py-0.5 text-2xs font-medium leading-4 text-emerald-700">{tt.cockpit.merged}</span>
    </Tooltip>
  ) : null;

  const accentColor = domains.colorOf(t.domain);
  const done = t.done || isDoneFx;
  const dim = done;
  const mutedBar = t.done || t.rejected || isDoneFx;
  const checkVisible = done || selected || busy;
  const handleCheckToggle = onToggle ?? (onToggleTodo ? () => onToggleTodo(t, e.key) : undefined);
  const rightSlot: ReactNode = handleCheckToggle ? (
    <div
      className={`mt-0.5 shrink-0 transition-opacity duration-150 ${
        checkVisible
          ? "opacity-100"
          : "opacity-0 group-hover:opacity-100 focus-within:opacity-100 [@media(hover:none)]:opacity-100"
      }`}
    >
      <Checkbox
        shape="circle"
        size="sm"
        checked={t.done || isDoneFx}
        onCheckedChange={handleCheckToggle}
        color={accentColor}
        disabled={busy && !isDoneFx}
        className={isDoneFx ? "pointer-events-none" : undefined}
        stopPropagation
        aria-label={t.done ? tt.cockpit.markUndone : tt.cockpit.markDone}
      />
    </div>
  ) : null;

  const fallbackContext = !source.coversContext ? parsed.context : "";
  const hasLeftSource = Boolean(source.label || fallbackContext);
  const hasLeftMeta = hasLeftSource || hasAttachments || showDomain || tags.length > 0;
  const hasRightMeta = Boolean(showUrgentPrio || arriving || statusBadge || timeMeta);
  const hasMeta = hasLeftMeta || hasRightMeta;

  const leaveTransform = !isLeaving ? ""
    : fx?.kind === "snooze" ? "translate-x-4 opacity-0"
    : "translate-x-2 scale-[0.985] opacity-0";

  const rowZ = isLeaving ? "z-0" : selected ? (ringGliding ? "z-[15]" : "z-[5]") : "z-0";
  const cardSurfaceCls = dim
    ? "bg-white/75 hover:bg-white/95"
    : selected
      ? "zeno-queue-card-selected"
      : "bg-white";

  const useLayoutAnim = animateLayout && !isLeaving;
  return (
    <motion.div
      layout={useLayoutAnim ? "position" : false}
      layoutId={useLayoutAnim ? layoutId : undefined}
      transition={SPRING_LAYOUT}
      className={`relative grid min-w-0 grid-cols-[minmax(0,1fr)] transition-[grid-template-rows,opacity,margin] duration-[190ms] ease-[cubic-bezier(0.23,1,0.32,1)] motion-reduce:transition-none ${rowZ} ${isLeaving ? "pointer-events-none mb-0 grid-rows-[0fr] opacity-0" : "zeno-queue-row-wrap grid-rows-[1fr] opacity-100"}`}
    >
      <div className={isLeaving ? "min-h-0 min-w-0 overflow-hidden" : "min-h-0 min-w-0"}>
        <div
          data-key={e.key} onClick={() => onSelect(e.key)} style={domStyle(accentColor)}
          className={`zeno-queue-card group relative cursor-pointer scroll-my-12 rounded-xl text-left transition-[background-color,box-shadow,transform,opacity] duration-150 ease-out ${leaveTransform} ${cardSurfaceCls} ${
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
          {arriving && !isLeaving && <ReplyArrival onDone={() => markReplyAnnounced(t, workbench)} />}
          <div className={`relative z-10 min-w-0 overflow-hidden transition-opacity duration-150 ${dim ? "opacity-75 group-hover:opacity-100" : ""}`}>
            <div className="flex items-start justify-between gap-2">
              <div className={`zeno-queue-title min-w-0 flex-1 line-clamp-2 text-sm leading-[1.45] tracking-[-0.01em] transition-colors duration-150 ${done ? "font-normal text-stone-400 line-through" : "font-medium text-stone-900"}`}>{title}</div>
              {rightSlot}
            </div>
            {hasMeta && (
              <div className="zeno-queue-meta flex min-h-5 items-center justify-between gap-2 text-xs leading-4 text-stone-400">
                <div className="flex min-w-0 flex-1 items-center gap-1.5">
                  {/* `#tag` chips lead the meta line so a long (clamped) title never hides them. */}
                  {tags.map((tag) => <TagChip key={tag} tag={tag} active={Boolean(activeTag && sameTag(activeTag, tag))} onClick={onTag} />)}
                  <CardSourceInline source={source} fallbackText={fallbackContext} />
                  {hasAttachments && (
                    <Tooltip content={tt.cockpit.hasAttachmentTip}>
                      <span className="inline-flex shrink-0 items-center text-stone-400/85" aria-label={tt.cockpit.hasAttachmentTip}>
                        <Paperclip className="h-3 w-3" aria-hidden="true" />
                      </span>
                    </Tooltip>
                  )}
                  {showDomain && (
                    <span className={(hasLeftSource || hasAttachments) ? "ml-1 shrink-0" : "shrink-0"}>
                      <DomainInline domain={t.domain} muted={mutedBar} />
                    </span>
                  )}
                </div>
                {hasRightMeta && (
                  <div className="flex shrink-0 items-center gap-1.5">
                    {showUrgentPrio && <PriorityPill prio={prio} />}
                    {arriving && <ReplyCheck />}
                    {statusBadge}
                    <CardTimeInline meta={timeMeta} />
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      </div>
    </motion.div>
  );
});
