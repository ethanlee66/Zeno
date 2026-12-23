import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { LayoutGroup, motion } from "motion/react";
import { CheckCircle2, Plus, X } from "lucide-react";
import { zenoReaction } from "../configBus";
import { DOM_CLS, domStyle, isSingleSpace, useDomains, type OpenMessageFn } from "../domains";
import type { DomainScope, OverviewResponse, TodoItem } from "../types";
import { tr, useT } from "../i18n";
import {
  buildDone, buildQueue, buildSnoozed, compareActiveEntities, compareOpenTodos,
  compareTodosByPriority, countQueueOpen, mergeHintFor, SEGMENT_ORDER, todoEntityKey,
  type Segment, type TodoEntity,
} from "../utils/cockpit";
import { SPRING_SNAPPY } from "../utils/motion";
import { useReplySeen } from "../utils/replySeen";
import {
  hasOpenOverlay, hasTextSelection, isAltOnly, isEditableTarget, isImeComposing,
  isMacPlatform, isModShift, isPlainSingleKey, isPrimaryMod, shortcutHint, useSingleKeyShortcuts,
} from "../utils/shortcuts";
import { sameTag, tagCounts } from "../utils/tags";
import { attentionCounts, snoozePreset, type AttentionKind } from "../utils/todoMeta";
import { todoKey, useTodoActions, type PatchTodoFn, type ReplaceTodosFn, type ToastFn } from "../utils/useTodoActions";
import { DetailPane } from "./DetailPane";
import type { AgentSessionHandle } from "./session";
import type { TodoDraftSectionHandle } from "./todo-workbench/TodoDraftSection";
import { EmptyLine, FirstStepsEmpty, InboxZeroCelebration, QueueRow, QueueSection, type RowFx } from "./TodayQueueParts";
import { Button, Dialog, DialogDescription, DialogTitle, ResizeHandle, Select, SheetContent, Tooltip, useResizableWidth, type SelectOption } from "./ui";

function useMediaQuery(query: string): boolean {
  const [match, setMatch] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const mql = window.matchMedia(query);
    const on = () => setMatch(mql.matches);
    mql.addEventListener("change", on);
    return () => mql.removeEventListener("change", on);
  }, [query]);
  return match;
}

const formatMonthDay = (now: Date) => tr().todos.monthDay(now.getMonth() + 1, now.getDate());

interface TodayCockpitProps {
  data: OverviewResponse; domainScope: DomainScope;
  segment?: Segment; onSegmentChange?: (seg: Segment) => void;
  /** Show the inline segment tab bar on desktop (always shown on narrow/mobile screens). */
  showSegmentTabs?: boolean;
  groupBy?: GroupBy; onGroupByChange?: (g: GroupBy) => void;
  layoutResetNonce?: number;
  selectedKey: string | null; onSelectedKeyChange: (key: string | null) => void;
  focusRequest?: { key: string; nonce: number } | null; onFocusApplied?: () => void;
  attention: AttentionKind | null; attentionNonce: number;
  onToggleAttention: (kind: AttentionKind) => void; onClearAttention: () => void; keyboardEnabled: boolean;
  /** `#tag` filter (App-level, not persisted): applies to every segment; null = all. */
  tag: string | null; onToggleTag: (tag: string) => void; onClearTag: () => void;
  onChanged: () => void; onToast: ToastFn; onTodosReplaced: ReplaceTodosFn; onTodoPatched?: PatchTodoFn; onOpenMessage: OpenMessageFn;
  onOpenQuickAdd: () => void;
}

export type GroupBy = "urgency" | "domain" | "priority";
const GROUP_BY_KEY = "zeno.cockpit.groupBy";
const prefersReducedMotion = () => typeof window !== "undefined" && Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
const waitMs = (ms: number) => new Promise<void>((r) => { window.setTimeout(r, ms); });

export function TodayCockpit({
  data, domainScope, segment: controlledSegment, onSegmentChange, showSegmentTabs = false,
  groupBy: controlledGroupBy, onGroupByChange, layoutResetNonce = 0,
  selectedKey, onSelectedKeyChange: setSelectedKey, focusRequest = null, onFocusApplied,
  attention, attentionNonce, onToggleAttention, onClearAttention, tag, onToggleTag, onClearTag,
  keyboardEnabled, onChanged, onToast, onTodosReplaced, onTodoPatched, onOpenMessage, onOpenQuickAdd,
}: TodayCockpitProps) {
  const domains = useDomains();
  const t = useT().todos;
  const tc = t.cockpit;
  const [singleKeyShortcuts] = useSingleKeyShortcuts();
  const isMac = isMacPlatform(window.zenoDesktop?.platform);
  // Single-space mode: no domain badges and no "by domain" grouping.
  const single = isSingleSpace(domains.list);
  const GROUP_BY_OPTIONS: SelectOption<GroupBy>[] = (single ? (["urgency", "priority"] as const) : (["urgency", "domain", "priority"] as const)).map((g) => ({ value: g, label: tc.groupBy[g] }));
  const [localSegment, setLocalSegment] = useState<Segment>("queue");
  const segment = controlledSegment ?? localSegment;
  const setSegment = useCallback((seg: Segment) => {
    setLocalSegment(seg);
    onSegmentChange?.(seg);
  }, [onSegmentChange]);

  const autoSelectRef = useRef(true);
  const lastIndexRef = useRef(0);
  const appliedAttentionNonceRef = useRef(attentionNonce);
  const [sessionDone, setSessionDone] = useState<Set<string>>(new Set());
  const [rowFx, setRowFx] = useState<Record<string, RowFx>>({});
  const setFx = useCallback((key: string, fx: RowFx | null) => {
    setRowFx((prev) => {
      if (!fx) { if (!(key in prev)) return prev; const next = { ...prev }; delete next[key]; return next; }
      return { ...prev, [key]: fx };
    });
  }, []);

  const [localGroupBy, setLocalGroupBy] = useState<GroupBy>(() => {
    try { const v = localStorage.getItem(GROUP_BY_KEY); return v === "domain" || v === "priority" || v === "urgency" ? v : "urgency"; }
    catch { return "urgency"; }
  });
  const rawGroupBy = controlledGroupBy ?? localGroupBy;
  const groupBy: GroupBy = single && rawGroupBy === "domain" ? "urgency" : rawGroupBy;
  const setGroupBy = (g: GroupBy) => {
    setLocalGroupBy(g);
    onGroupByChange?.(g);
    try { localStorage.setItem(GROUP_BY_KEY, g); } catch { /* ignore */ }
  };

  const isWide = useMediaQuery("(min-width: 1024px)");
  const cockpitRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const detailRef = useRef<HTMLDivElement>(null);
  const composerRef = useRef<AgentSessionHandle | null>(null);
  const draftRef = useRef<TodoDraftSectionHandle | null>(null);
  const queueResize = useResizableWidth({ storageKey: "zeno.layout.cockpitQueueWidth", defaultWidth: 416, min: 300, max: 680, containerRef: cockpitRef, minSiblingWidth: 360 });
  const resetQueueWidth = queueResize.reset;
  useEffect(() => { if (layoutResetNonce > 0) resetQueueWidth(); }, [layoutResetNonce, resetQueueWidth]);
  const todoActions = useTodoActions({ onChanged, onToast, onTodosReplaced, onTodoPatched });

  useEffect(() => {
    if (appliedAttentionNonceRef.current === attentionNonce) return;
    appliedAttentionNonceRef.current = attentionNonce;
    setSegment("queue"); setSelectedKey(null); autoSelectRef.current = true;
  }, [attentionNonce, setSegment, setSelectedKey]);

  const now = useMemo(() => new Date(), [data]);
  const workbenches = data.todo_workbenches;
  const replySeen = useReplySeen();
  const openKey = attention === "action" ? selectedKey : null;
  const queue = useMemo(() => buildQueue(data.todos, domainScope, domains.ids, attention, now, workbenches, tag, openKey), [data.todos, domainScope, domains.ids, attention, now, workbenches, tag, openKey, replySeen]);
  // Tab counts and the inbox-zero reaction ignore both filters (attention and #tag).
  const queueUnfiltered = useMemo(() => (attention || tag ? buildQueue(data.todos, domainScope, domains.ids, null, now, workbenches) : queue), [attention, tag, data.todos, domainScope, domains.ids, now, workbenches, queue]);

  const att = useMemo(() => {
    const per = domains.scopeIds(domainScope).map((d) => attentionCounts(data.todos[d] ?? [], now));
    const actionQueue = buildQueue(data.todos, domainScope, domains.ids, "action", now, workbenches);
    return {
      overdue: per.reduce((n, d) => n + d.overdue, 0),
      today: per.reduce((n, d) => n + d.today, 0),
      action: countQueueOpen(actionQueue),
    };
  }, [data.todos, domainScope, domains, now, workbenches, replySeen]);

  const awaitingRows = queue.awaitingRows;
  const filteredActiveRows = useMemo(() => queue.activeRows.slice().sort((a, b) => compareActiveEntities(a, b, groupBy, domains.ids, now)), [queue.activeRows, groupBy, domains.ids, now]);
  const filteredTodoRows = useMemo(() => queue.todoRows.slice().sort((a, b) => (groupBy === "priority" ? compareTodosByPriority : compareOpenTodos)(a.todo, b.todo, now)), [queue.todoRows, groupBy, now]);

  const todoGroups = useMemo(() => {
    if (groupBy === "urgency") return [{ id: "all", label: "", rows: filteredTodoRows }];
    const order = groupBy === "domain"
      ? domains.list.map((d) => ({ id: d.id, label: d.label, match: (t: TodoItem) => t.domain === d.id }))
      : [...["P0", "P1", "P2", "P3"].map((p) => ({ id: p, label: p, match: (t: TodoItem) => t.priority === p })), { id: "none", label: tc.noPriority, match: (t: TodoItem) => !["P0", "P1", "P2", "P3"].includes(t.priority ?? "") }];
    return order.map((g) => ({ id: g.id, label: g.label, rows: filteredTodoRows.filter((e) => g.match(e.todo)) })).filter((g) => g.rows.length > 0);
  }, [filteredTodoRows, groupBy, domains, tc]);

  const scopeBlank = useMemo(() => domains.scopeIds(domainScope).every((d) => (data.todos[d] ?? []).length === 0), [data.todos, domainScope, domains]);
  const snoozedAll = useMemo(() => buildSnoozed(data.todos, domainScope, domains.ids, now), [data.todos, domainScope, domains.ids, now]);
  const doneAll = useMemo(() => buildDone(data.todos, domainScope, domains.ids, sessionDone, now), [data.todos, domainScope, domains.ids, sessionDone, now]);
  const snoozedRows = useMemo(() => (tag ? buildSnoozed(data.todos, domainScope, domains.ids, now, tag) : snoozedAll), [tag, data.todos, domainScope, domains.ids, now, snoozedAll]);
  const doneRows = useMemo(() => (tag ? buildDone(data.todos, domainScope, domains.ids, sessionDone, now, tag) : doneAll), [tag, data.todos, domainScope, domains.ids, sessionDone, now, doneAll]);
  // Tag pills: the tags of the current segment's list before the tag filter (so picking one never hides the others).
  const tagStats = useMemo(() => {
    const base = segment === "snoozed" ? snoozedAll : segment === "done" ? doneAll
      : (() => { const q = attention ? buildQueue(data.todos, domainScope, domains.ids, attention, now, workbenches) : queueUnfiltered; return [...q.awaitingRows, ...q.activeRows, ...q.todoRows]; })();
    const all = tagCounts(base.map((e) => e.todo));
    const stats = all.slice(0, 8);
    if (tag && !stats.some((x) => sameTag(x.tag, tag))) stats.push(all.find((x) => sameTag(x.tag, tag)) ?? { tag, count: 0 });
    return stats;
  }, [segment, snoozedAll, doneAll, attention, data.todos, domainScope, domains.ids, now, workbenches, queueUnfiltered, tag]);
  // Drop a filter whose tag no longer exists anywhere in scope (edited away / todo deleted).
  const tagExists = useMemo(() => !tag || domains.scopeIds(domainScope).some((d) => (data.todos[d] ?? []).some((t) => (t.tags ?? []).some((x) => sameTag(x, tag)))), [tag, data.todos, domainScope, domains]);
  useEffect(() => { if (!tagExists) onClearTag(); }, [tagExists, onClearTag]);

  const rows = useMemo<TodoEntity[]>(() =>
    segment === "snoozed" ? snoozedRows : segment === "done" ? doneRows
      : [...awaitingRows, ...filteredActiveRows, ...todoGroups.flatMap((g) => g.rows)],
    [segment, awaitingRows, filteredActiveRows, todoGroups, snoozedRows, doneRows]
  );

  const counts: Record<Segment, number> = {
    queue: countQueueOpen(queueUnfiltered),
    snoozed: snoozedAll.length,
    done: doneAll.length,
  };
  const tabUnderlineId = useId();
  const prevQueueRef = useRef({ scope: domainScope, count: counts.queue });
  useEffect(() => {
    const prev = prevQueueRef.current;
    prevQueueRef.current = { scope: domainScope, count: counts.queue };
    if (prev.scope === domainScope && prev.count > 0 && counts.queue === 0) zenoReaction.emit("happy_orbit");
  }, [counts.queue, domainScope]);

  useEffect(() => {
    if (focusRequest && rows.some((r) => r.key === focusRequest.key)) {
      autoSelectRef.current = true;
      setSelectedKey(focusRequest.key);
      onFocusApplied?.();
      return;
    }
    if (!rows.length) { if (selectedKey !== null) setSelectedKey(null); return; }
    const idx = selectedKey ? rows.findIndex((r) => r.key === selectedKey) : -1;
    if (idx >= 0) { lastIndexRef.current = idx; return; }
    if (selectedKey === null && (!autoSelectRef.current || !isWide)) return;
    setSelectedKey(rows[selectedKey ? Math.min(lastIndexRef.current, rows.length - 1) : 0].key);
  }, [rows, selectedKey, setSelectedKey, isWide, focusRequest, onFocusApplied]);

  const selected = useMemo(() => rows.find((r) => r.key === selectedKey) ?? null, [rows, selectedKey]);

  useEffect(() => {
    if (!selectedKey) return;
    listRef.current?.querySelector(`[data-key="${CSS.escape(selectedKey)}"]`)?.scrollIntoView({ block: "nearest" });
  }, [selectedKey]);

  const select = useCallback((key: string | null) => { autoSelectRef.current = key !== null; setSelectedKey(key); }, [setSelectedKey]);
  const switchSegment = useCallback((seg: Segment) => { setSegment(seg); setSelectedKey(null); autoSelectRef.current = true; }, [setSegment, setSelectedKey]);
  const selectedIdx = useMemo(() => (selectedKey ? rows.findIndex((r) => r.key === selectedKey) : -1), [rows, selectedKey]);
  const stepSelect = useCallback((dir: -1 | 1) => {
    if (!rows.length) return;
    const cur = selectedKey ? rows.findIndex((r) => r.key === selectedKey) : -1;
    select(rows[cur < 0 ? (dir > 0 ? 0 : rows.length - 1) : Math.max(0, Math.min(rows.length - 1, cur + dir))].key);
  }, [rows, selectedKey, select]);

  const nextKeyAfter = (key: string) => {
    const i = rows.findIndex((r) => r.key === key);
    if (i < 0) return null;
    return (rows[i + 1] ?? rows[i - 1])?.key ?? null;
  };

  async function toggleTodo(t: TodoItem, fromKey: string) {
    if (rowFx[fromKey] || todoActions.busyKey === todoKey(t)) return;
    const next = nextKeyAfter(fromKey);
    const completing = !t.done;
    const animateExit = completing && segment !== "done" && !prefersReducedMotion();
    const movedSelection = animateExit && selectedKey === fromKey && Boolean(next);
    if (animateExit) {
      setFx(fromKey, { kind: "done", stage: "mark" });
      await waitMs(220);
      setFx(fromKey, { kind: "done", stage: "leave" });
      if (movedSelection && next) select(next);
      await waitMs(210);
    }
    const ok = await todoActions.toggle(t);
    setFx(fromKey, null);
    if (!ok) {
      if (movedSelection) select(fromKey);
      return;
    }
    if (completing) {
      setSessionDone((prev) => new Set(prev).add(todoEntityKey(t)));
      if (t.priority === "P0" || t.priority === "P1") zenoReaction.emit("wink");
    }
    if (!movedSelection && next && selectedKey === fromKey) select(next);
  }

  async function snoozeTodo(t: TodoItem, snooze: string | null, fromKey: string) {
    if (rowFx[fromKey] || todoActions.busyKey === todoKey(t)) return;
    const next = nextKeyAfter(fromKey);
    const animateExit = !prefersReducedMotion() && ((segment === "queue" && Boolean(snooze)) || (segment === "snoozed" && snooze === null));
    const movedSelection = animateExit && selectedKey === fromKey && Boolean(next);
    if (animateExit) {
      setFx(fromKey, { kind: "snooze", stage: "leave" });
      if (movedSelection && next) select(next);
      await waitMs(210);
    }
    const ok = await todoActions.setSnooze(t, snooze);
    setFx(fromKey, null);
    if (!ok) {
      if (movedSelection) select(fromKey);
      return;
    }
    if (!movedSelection && next && selectedKey === fromKey && (segment === "queue" || snooze === null)) select(next);
  }

  const keyHandlerRef = useRef<(e: KeyboardEvent) => void>(() => {});
  keyHandlerRef.current = (e: KeyboardEvent) => {
    if (!keyboardEnabled || e.defaultPrevented || isImeComposing(e) || hasOpenOverlay()) return;
    // `⌘⇧C` / `Ctrl+Shift+C` works anywhere on the selected todo (except when copying selected text): copies reply draft & marks done.
    if (isModShift(e) && e.code === "KeyC" && !e.repeat && !hasTextSelection() && selected?.kind === "todo") {
      if (todoActions.busyKey !== todoKey(selected.todo)) {
        e.preventDefault();
        void draftRef.current?.copyAndComplete();
      }
      return;
    }
    if (isEditableTarget(e.target)) return;
    const k = e.key;

    // Safe modifier combos (always enabled, immune to accidental typing / IME)
    if (isAltOnly(e) && !e.repeat && (e.code === "Digit1" || e.code === "Digit2" || e.code === "Digit3")) {
      e.preventDefault();
      switchSegment(SEGMENT_ORDER[Number(e.code.slice(5)) - 1]);
      return;
    }
    if (selected?.kind === "todo" && todoActions.busyKey !== todoKey(selected.todo) && !e.repeat) {
      if (isPrimaryMod(e) && k === "Enter") {
        e.preventDefault();
        void toggleTodo(selected.todo, selected.key);
        return;
      }
      if (isAltOnly(e) && e.code === "KeyL" && !selected.todo.done) {
        e.preventDefault();
        void snoozeTodo(selected.todo, snoozePreset("tomorrow"), selected.key);
        return;
      }
      if (isAltOnly(e) && e.code === "KeyE") {
        if (draftRef.current?.focusDraft()) e.preventDefault();
        return;
      }
    }

    // Safe navigation keys
    if (!isPlainSingleKey(e)) return;
    if (k === "ArrowDown" || k === "ArrowUp") {
      if (!rows.length) return;
      e.preventDefault();
      stepSelect(k === "ArrowDown" ? 1 : -1);
      return;
    }
    if (k === "Escape") { if (selectedKey && !draftRef.current?.closePanel()) select(null); return; }
    if (k === "Enter" && !e.repeat) { const tag = (e.target as HTMLElement | null)?.tagName; if (tag !== "BUTTON" && tag !== "A" && selected) { e.preventDefault(); detailRef.current?.focus(); } return; }
    if (e.code === "KeyR" && !e.repeat && !hasTextSelection() && selected?.kind === "todo") {
      e.preventDefault();
      composerRef.current?.focus();
      return;
    }
    if (e.code === "KeyE" && !e.repeat && !hasTextSelection() && selected?.kind === "todo") {
      if (draftRef.current?.focusDraft()) e.preventDefault();
      return;
    }

    // Optional single-key shortcuts (advanced mode, opt-in via Settings)
    if (!singleKeyShortcuts || hasTextSelection()) return;
    if (e.code === "KeyJ" || e.code === "KeyK") {
      if (!rows.length) return;
      e.preventDefault();
      stepSelect(e.code === "KeyJ" ? 1 : -1);
      return;
    }
    if (k >= "1" && k <= "3" && !e.repeat) { e.preventDefault(); switchSegment(SEGMENT_ORDER[Number(k) - 1]); return; }
    if (!selected || e.repeat) return;
    if (selected.kind === "todo" && todoActions.busyKey !== todoKey(selected.todo)) {
      if (e.code === "KeyX") { e.preventDefault(); void toggleTodo(selected.todo, selected.key); }
      else if (e.code === "KeyL" && !selected.todo.done) { e.preventDefault(); void snoozeTodo(selected.todo, snoozePreset("tomorrow"), selected.key); }
    }
  };
  useEffect(() => { const h = (e: KeyboardEvent) => keyHandlerRef.current(e); window.addEventListener("keydown", h); return () => window.removeEventListener("keydown", h); }, []);

  const showDetailSheet = !isWide && selected !== null;
  const showDomainAll = domainScope === "all" && !single;
  const showDomainOnRow = showDomainAll && !(segment === "queue" && groupBy === "domain");
  const showPriorityOnRow = !(segment === "queue" && groupBy === "priority");
  const hasTodayQueueItems = awaitingRows.length > 0 || filteredActiveRows.length > 0 || filteredTodoRows.length > 0;

  const renderRow = (e: TodoEntity, opts: { showDomain: boolean; showPriority: boolean; seg?: Segment; layoutPrefix?: string }) => {
    const t = e.todo;
    const fx = rowFx[e.key];
    return (
      <QueueRow
        key={e.key} e={e} now={now} segment={opts.seg ?? "queue"}
        selected={e.key === selectedKey} showDomain={opts.showDomain} showPriority={opts.showPriority}
        busy={Boolean(todoActions.busyKey === todoKey(t) || fx)} onToggle={() => void toggleTodo(t, e.key)} onSelect={select}
        codeMerged={Boolean(mergeHintFor(data, t)?.all_merged)} workbench={workbenches?.[t.domain]?.[t.id] ?? null} fx={fx}
        layoutId={opts.layoutPrefix ? `${opts.layoutPrefix}:${e.key}` : undefined}
        selectionRingId={`sel-${segment}-${domainScope}`}
        activeTag={tag} onTag={onToggleTag}
      />
    );
  };

  const lastMobileSelectedRef = useRef<TodoEntity | null>(null);
  if (selected) lastMobileSelectedRef.current = selected;
  const detailEntity = isWide ? selected : (selected ?? lastMobileSelectedRef.current);

  const detail = (
    <DetailPane
      entity={detailEntity} now={now} data={data} detailRef={detailRef} composerRef={composerRef} draftRef={draftRef}
      segment={segment}
      busyTodo={detailEntity ? todoActions.busyKey === todoKey(detailEntity.todo) : false}
      canStepPrev={selectedIdx > 0}
      canStepNext={selectedIdx >= 0 && selectedIdx < rows.length - 1}
      onStepSelect={rows.length > 1 ? stepSelect : undefined}
      onToggleTodo={detailEntity ? (t) => void toggleTodo(t, detailEntity.key) : undefined}
      onSnoozeTodo={detailEntity ? (t, s) => void snoozeTodo(t, s, detailEntity.key) : undefined}
      onDueTodo={detailEntity ? (t, d) => void todoActions.setDue(t, d) : undefined}
      onOpenMessage={onOpenMessage} onChanged={onChanged} onToast={onToast}
      onClose={isWide ? undefined : () => select(null)}
    />
  );

  const renderInlineTabs = !isWide || showSegmentTabs;
  const headerTitle = domainScope !== "all"
    ? domains.labelOf(domainScope)
    : segment === "queue"
      ? tc.title
      : t.segment[segment];

  return (
    <div ref={cockpitRef} className="flex h-full min-h-0 w-full flex-1 overflow-hidden bg-white">
      <section style={isWide ? { width: queueResize.width } : undefined} className={`@container flex h-full min-h-0 flex-col overflow-hidden bg-subtle ${isWide ? "shrink-0" : "w-full"}`}>
        <div className={`flex shrink-0 items-start justify-between gap-2 px-4 pt-3.5 ${renderInlineTabs ? "pb-3" : "border-b border-border-subtle pb-3"}`}>
          <div className="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-1.5">
            <div className="flex h-7 min-w-0 items-center gap-2">
              {domainScope !== "all" && (
                <span className={`size-2 shrink-0 rounded-full ${DOM_CLS.dot}`} style={domStyle(domains.colorOf(domainScope))} aria-hidden="true" />
              )}
              <h1 className="truncate text-base font-semibold tracking-tight text-stone-900">{headerTitle}</h1>
              {!renderInlineTabs && domainScope !== "all" && segment !== "queue" && (
                <span className="shrink-0 rounded-md bg-pill px-1.5 py-0.5 text-xs font-medium text-stone-600">{t.segment[segment]}</span>
              )}
              {!renderInlineTabs && counts[segment] > 0 && (
                <span className="shrink-0 text-xs font-medium tabular-nums text-stone-400">{counts[segment]}</span>
              )}
              <span className="shrink-0 text-xs tabular-nums text-stone-400 @max-[22rem]:hidden">{formatMonthDay(now)}</span>
            </div>
            {(att.overdue > 0 || att.today > 0 || att.action > 0) && segment === "queue" && (
              <div className="flex shrink-0 items-center gap-1.5">
                {att.overdue > 0 && <button type="button" onClick={() => onToggleAttention("overdue")} className={`inline-flex h-6 items-center rounded-full px-2 text-xs font-medium tabular-nums transition ${attention === "overdue" ? "bg-rose-600 text-white" : "bg-rose-50 text-rose-700 hover:bg-rose-100"}`}>{tc.overdue(att.overdue)}</button>}
                {att.today > 0 && <button type="button" onClick={() => onToggleAttention("today")} className={`inline-flex h-6 items-center rounded-full px-2 text-xs font-medium tabular-nums transition ${attention === "today" ? "bg-amber-600 text-white" : "bg-amber-50 text-amber-800 hover:bg-amber-100"}`}>{tc.dueToday(att.today)}</button>}
                {att.action > 0 && <button type="button" onClick={() => onToggleAttention("action")} className={`inline-flex h-6 items-center rounded-full px-2 text-xs font-medium tabular-nums transition ${attention === "action" ? "bg-brand text-white" : "bg-brand-tint text-brand-ink hover:bg-brand-tint-hover"}`}>{tc.needsAction(att.action)}</button>}
              </div>
            )}
            {tagStats.length > 0 && (
              <div className="flex min-w-0 flex-wrap items-center gap-1.5" role="group" aria-label={tc.tagFilterAria}>
                {tagStats.map(({ tag: tg, count }) => {
                  const active = Boolean(tag && sameTag(tag, tg));
                  return (
                    <button key={tg} type="button" aria-pressed={active} onClick={() => onToggleTag(tg)} className={`inline-flex h-6 max-w-[11rem] items-center gap-1 rounded-full px-2 text-xs font-medium transition ${active ? "bg-stone-800 text-white" : "bg-pill text-stone-600 hover:bg-pill-hover hover:text-stone-900"}`}>
                      <span className="truncate">#{tg}</span>
                      {count > 0 && <span className={`tabular-nums ${active ? "text-white/70" : "text-stone-400"}`}>{count}</span>}
                    </button>
                  );
                })}
              </div>
            )}
            {!renderInlineTabs && attention && segment === "queue" && (
              <button type="button" onClick={onClearAttention} className="zeno-badge-pop inline-flex h-6 items-center gap-0.5 rounded-full bg-pill px-2.5 text-xs font-medium text-stone-700 transition hover:bg-pill-hover hover:text-stone-900">
                {tc.onlyShowKind(attention)}<X className="h-3 w-3" />
              </button>
            )}
            {!renderInlineTabs && tag && (
              <button type="button" onClick={onClearTag} className="zeno-badge-pop inline-flex h-6 max-w-[12rem] items-center gap-0.5 rounded-full bg-pill px-2.5 text-xs font-medium text-stone-700 transition hover:bg-pill-hover hover:text-stone-900">
                <span className="truncate">{tc.onlyShowTag(tag)}</span><X className="h-3 w-3 shrink-0" />
              </button>
            )}
          </div>
          <div className="flex h-7 shrink-0 items-center gap-0.5">
            <Tooltip content={tc.addTodo} shortcut={shortcutHint("quickAdd", isMac)}><Button variant="ghost" size="icon-sm" onClick={onOpenQuickAdd} aria-label={tc.addTodo} className="text-stone-400"><Plus className="h-3.5 w-3.5" /></Button></Tooltip>
            {segment === "queue" && <Select value={groupBy} onValueChange={setGroupBy} options={GROUP_BY_OPTIONS} aria-label={tc.groupByAria} triggerClassName="h-7 border-transparent bg-transparent px-1.5 text-stone-500 shadow-none hover:border-transparent hover:bg-pill hover:text-stone-900" />}
          </div>
        </div>

        {renderInlineTabs && (
          <div className="flex shrink-0 items-center justify-between gap-2 border-b border-border-subtle px-4">
            <div className="flex items-center gap-5" role="tablist">
              {SEGMENT_ORDER.map((seg, i) => {
                const active = segment === seg;
                return (
                  <Tooltip key={seg} content={t.segment[seg]} shortcut={shortcutHint((`tab${i + 1}`) as "tab1" | "tab2" | "tab3", isMac)}>
                    <button type="button" role="tab" aria-selected={active} onClick={() => switchSegment(seg)} className={`relative inline-flex items-center gap-1.5 pb-2 text-sub transition-colors duration-150 ${active ? "font-semibold text-stone-900" : "text-stone-500 hover:text-stone-800"}`}>
                      <span>{t.segment[seg]}</span>
                      {counts[seg] > 0 && <span className={`text-xs tabular-nums transition-colors duration-150 ${active ? "text-brand-ink" : "text-stone-400"}`}>{counts[seg]}</span>}
                      {active && (
                        <motion.span
                          layoutId={`cockpit-tab-${tabUnderlineId}`}
                          transition={SPRING_SNAPPY}
                          aria-hidden="true"
                          className="pointer-events-none absolute inset-x-0 bottom-0 h-[2px] rounded-full bg-brand"
                        />
                      )}
                    </button>
                  </Tooltip>
                );
              })}
            </div>
            {((attention && segment === "queue") || tag) && (
              <div className="mb-1 flex min-w-0 items-center gap-1.5">
                {attention && segment === "queue" && (
                  <button type="button" onClick={onClearAttention} className="zeno-badge-pop inline-flex items-center gap-0.5 rounded-full bg-pill px-2.5 py-0.5 text-xs font-medium leading-4 text-stone-700 transition hover:bg-pill-hover hover:text-stone-900">
                    {tc.onlyShowKind(attention)}<X className="h-3 w-3" />
                  </button>
                )}
                {tag && (
                  <button type="button" onClick={onClearTag} className="zeno-badge-pop inline-flex max-w-[12rem] items-center gap-0.5 rounded-full bg-pill px-2.5 py-0.5 text-xs font-medium leading-4 text-stone-700 transition hover:bg-pill-hover hover:text-stone-900">
                    <span className="truncate">{tc.onlyShowTag(tag)}</span><X className="h-3 w-3 shrink-0" />
                  </button>
                )}
              </div>
            )}
          </div>
        )}

        <motion.div ref={listRef} layoutScroll className="min-h-0 flex-1 overflow-x-hidden overflow-y-auto">
          <LayoutGroup id={`cockpit-${segment}-${domainScope}`}>
            <div className="px-3.5 pt-2.5 pb-6">
              {segment === "queue" ? (
                <div className="space-y-4">
                  {!hasTodayQueueItems ? (
                    attention || tag ? (
                      <div className="zeno-detail-enter flex flex-col items-center justify-center gap-1.5 px-6 py-16 text-center">
                        <CheckCircle2 className="h-5 w-5 text-emerald-500/70" />
                        <p className="text-xs font-medium text-stone-600">{attention ? tc.noneAttentionKind(attention) : tc.noneTag(tag ?? "")}</p>
                        {tag && <Button variant="ghost" size="sm" onClick={onClearTag}>{tc.onlyShowTag(tag)}<X className="h-3 w-3" /></Button>}
                      </div>
                    ) : scopeBlank ? (
                      <FirstStepsEmpty onOpenQuickAdd={onOpenQuickAdd} />
                    ) : (
                      <InboxZeroCelebration scoped={domainScope !== "all"} />
                    )
                  ) : (
                    <>
                      {awaitingRows.length > 0 && <QueueSection title={tc.awaitingDelivery} count={awaitingRows.length} accent="violet">{awaitingRows.map((e) => renderRow(e, { showDomain: showDomainAll, showPriority: true, layoutPrefix: `q-${domainScope}` }))}</QueueSection>}
                      {filteredActiveRows.length > 0 && <QueueSection title={tc.inProgress} count={filteredActiveRows.length} accent="emerald">{filteredActiveRows.map((e) => renderRow(e, { showDomain: showDomainAll, showPriority: true, layoutPrefix: `q-${domainScope}` }))}</QueueSection>}
                      {filteredTodoRows.length > 0 && (
                        <QueueSection title={tc.upNext} count={filteredTodoRows.length} bodyClassName="space-y-3 pt-1">
                          {todoGroups.map((g) => (
                            <div key={g.id}>
                              {g.label && (
                                <div className="mb-2 flex items-center justify-between px-1 pt-0.5 text-xs font-medium text-stone-400">
                                  <span className="inline-flex items-center gap-1.5">
                                    {groupBy === "domain" && <span className={`h-1.5 w-1.5 rounded-full ${DOM_CLS.dot}`} style={domStyle(domains.colorOf(g.id))} />}
                                    <span>{g.label}</span>
                                  </span>
                                  <span className="tabular-nums">{tc.groupCount(g.rows.length)}</span>
                                </div>
                              )}
                              <div>{g.rows.map((e) => renderRow(e, { showDomain: showDomainOnRow, showPriority: showPriorityOnRow, layoutPrefix: `q-${domainScope}` }))}</div>
                            </div>
                          ))}
                        </QueueSection>
                      )}
                    </>
                  )}
                </div>
              ) : (() => {
                const list: TodoEntity[] = segment === "snoozed" ? snoozedRows : doneRows;
                const emptyText = tag ? tc.noneTag(tag) : segment === "snoozed" ? tc.emptySnoozed : tc.emptyDone;
                return list.length === 0 ? <EmptyLine text={emptyText} /> : <div>{list.map((e) => renderRow(e, { seg: segment, showDomain: showDomainAll, showPriority: segment === "snoozed" }))}</div>;
              })()}
            </div>
          </LayoutGroup>
        </motion.div>
      </section>

      {isWide ? (
        <>
          <ResizeHandle {...queueResize.handleProps} label={tc.resizeLabel} />
          <section className="hidden h-full min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-white lg:flex">{detail}</section>
        </>
      ) : (
        <Dialog open={showDetailSheet} onOpenChange={(open) => { if (!open) select(null); }}>
          <SheetContent side="bottom" aria-label={tc.detailAria}>
            <DialogTitle className="sr-only">{tc.detailTitle}</DialogTitle>
            <DialogDescription className="sr-only">{tc.detailDesc}</DialogDescription>
            {detail}
          </SheetContent>
        </Dialog>
      )}
    </div>
  );
}
