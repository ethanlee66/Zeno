import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { LayoutGroup, motion } from "motion/react";
import { AlarmClock, AlertCircle, Check, CheckCircle2, ChevronRight, FolderGit2, Inbox, Plus, Search, Settings2, Terminal, X } from "lucide-react";
import { fetchProposals } from "../api";
import { settingsSectionRequest, zenoReaction } from "../configBus";
import { DOM_CLS, domainBadgeInfo, domStyle, useDomains, type OpenMessageFn } from "../domains";
import type { ActionProposal, DomainId, DomainScope, OverviewResponse, TodoItem } from "../types";
import { tr, useT } from "../i18n";
import {
  buildDone, buildQueue, buildSnoozed, withoutProposalTodos, compareActiveEntities, compareOpenTodos,
  compareTodosByPriority, extractCardSource, mergeHintFor, parseRowDisplay, proposalEntityKey, rowTitle,
  SEGMENT_ORDER, todoEntityKey, type ProposalEntity, type Segment, type TodoEntity,
} from "../utils/cockpit";
import { SPRING_LAYOUT, SPRING_SNAPPY } from "../utils/motion";
import { attentionCounts, dueState, formatWhen, matchesAttention, snoozePreset, type AttentionKind } from "../utils/todoMeta";
import { todoKey, useTodoActions, type PatchTodoFn, type ReplaceTodosFn, type ToastFn } from "../utils/useTodoActions";
import { ActionBar, DetailPane, type AskZenoLaunch, type QueueEntity } from "./DetailPane";
import { ZenoLogo } from "./ZenoLogo";
import { Button, Checkbox, Collapsible, Dialog, DialogDescription, DialogTitle, Input, Kbd, ResizeHandle, Select, SheetContent, Tooltip, useResizableWidth, type SelectOption } from "./ui";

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

export function isEditable(el: EventTarget | null): boolean {
  const t = el as HTMLElement | null;
  if (!t?.tagName) return false;
  if (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || t.isContentEditable) return true;
  const role = t.getAttribute("role");
  return role === "combobox" || role === "listbox" || role === "option" || role === "switch";
}

export const hasOpenOverlay = (): boolean =>
  Boolean(document.querySelector('[data-zeno-popover], [data-radix-popper-content-wrapper], [role="dialog"][data-state="open"], [role="alertdialog"][data-state="open"], [role="listbox"]'));

const formatMonthDay = (now: Date) => tr().todos.monthDay(now.getMonth() + 1, now.getDate());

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

interface TodayCockpitProps {
  data: OverviewResponse; domainScope: DomainScope; attention: AttentionKind | null; attentionNonce: number;
  onToggleAttention: (kind: AttentionKind) => void; onClearAttention: () => void; keyboardEnabled: boolean;
  onChanged: () => void; onToast: ToastFn; onTodosReplaced: ReplaceTodosFn; onTodoPatched?: PatchTodoFn; onOpenMessage: OpenMessageFn;
  onAskZeno?: (launch: AskZenoLaunch) => void; onOpenQuickAdd: () => void;
}

type GroupBy = "urgency" | "domain" | "priority";
type RowFx = { kind: "done" | "snooze"; stage: "mark" | "leave" };
const isClosedSession = (p: ActionProposal) => p.status === "rejected" || p.status === "expired";
const GROUP_BY_KEY = "zeno.cockpit.groupBy";
const prefersReducedMotion = () => typeof window !== "undefined" && Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
const waitMs = (ms: number) => new Promise<void>((r) => { window.setTimeout(r, ms); });

export function TodayCockpit({
  data, domainScope, attention, attentionNonce, onToggleAttention, onClearAttention,
  keyboardEnabled, onChanged, onToast, onTodosReplaced, onTodoPatched, onOpenMessage, onAskZeno, onOpenQuickAdd,
}: TodayCockpitProps) {
  const domains = useDomains();
  const t = useT().todos;
  const tc = t.cockpit;
  const GROUP_BY_OPTIONS: SelectOption<GroupBy>[] = (["urgency", "domain", "priority"] as const).map((g) => ({ value: g, label: tc.groupBy[g] }));
  const [segment, setSegment] = useState<Segment>("queue");
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const autoSelectRef = useRef(true);
  const lastIndexRef = useRef(0);
  const [sessionDone, setSessionDone] = useState<Set<string>>(new Set());
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const searchInputRef = useRef<HTMLInputElement>(null);
  const [rowFx, setRowFx] = useState<Record<string, RowFx>>({});
  const setFx = useCallback((key: string, fx: RowFx | null) => {
    setRowFx((prev) => {
      if (!fx) { if (!(key in prev)) return prev; const next = { ...prev }; delete next[key]; return next; }
      return { ...prev, [key]: fx };
    });
  }, []);

  const [groupBy, setGroupByState] = useState<GroupBy>(() => {
    try { const v = localStorage.getItem(GROUP_BY_KEY); return v === "domain" || v === "priority" || v === "urgency" ? v : "urgency"; }
    catch { return "urgency"; }
  });
  const setGroupBy = (g: GroupBy) => { setGroupByState(g); try { localStorage.setItem(GROUP_BY_KEY, g); } catch { /* ignore */ } };

  const isWide = useMediaQuery("(min-width: 1024px)");
  const cockpitRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const detailRef = useRef<HTMLDivElement>(null);
  const queueResize = useResizableWidth({ storageKey: "zeno.layout.cockpitQueueWidth", defaultWidth: 420, min: 300, max: 680, containerRef: cockpitRef, minSiblingWidth: 360 });
  const todoActions = useTodoActions({ onChanged, onToast, onTodosReplaced, onTodoPatched });

  const [sessionPending, setSessionPending] = useState<ActionProposal[]>([]);
  const sessionProposalKeysRef = useRef<Set<string>>(new Set());
  useEffect(() => {
    let cancelled = false;
    void fetchProposals({ sessionLive: true }).then((res) => {
      if (cancelled) return;
      const next = (res.proposals ?? []).filter((p) => {
        const key = proposalEntityKey(p);
        if (isClosedSession(p)) { sessionProposalKeysRef.current.delete(key); return false; }
        if (p.session_active) sessionProposalKeysRef.current.add(key);
        return p.status === "pending_approval" || p.status === "failed" || p.status === "executing" || sessionProposalKeysRef.current.has(key);
      });
      setSessionPending((prev) => next.map((p) => {
        const old = prev.find((o) => o.id === p.id && o.domain === p.domain);
        return old && old.updated_at === p.updated_at && old.content_hash === p.content_hash && old.session_active === p.session_active ? old : p;
      }));
    }).catch(() => {});
    return () => { cancelled = true; };
  }, [data.generated_at]);

  const visibleSessions = useMemo(() => (domainScope === "all" ? sessionPending : sessionPending.filter((p) => p.domain === domainScope)), [sessionPending, domainScope]);
  const updateSessionProposal = useCallback((next: ActionProposal) => {
    const key = proposalEntityKey(next);
    if (isClosedSession(next)) {
      // A cancelled/expired card leaves the queue right away instead of lingering struck-through.
      sessionProposalKeysRef.current.delete(key);
      setSessionPending((prev) => prev.filter((p) => !(p.id === next.id && p.domain === next.domain)));
      return;
    }
    sessionProposalKeysRef.current.add(key);
    setSessionPending((prev) => {
      const idx = prev.findIndex((p) => p.id === next.id && p.domain === next.domain);
      if (idx >= 0) return prev.map((p, i) => (i === idx ? next : p));
      return next.status === "pending_approval" || next.status === "failed" ? [next, ...prev] : prev;
    });
  }, []);

  useEffect(() => { if (attentionNonce > 0) { setSegment("queue"); setSelectedKey(null); autoSelectRef.current = true; } }, [attentionNonce]);
  useEffect(() => { if (searchOpen) window.requestAnimationFrame(() => searchInputRef.current?.focus()); }, [searchOpen]);

  const now = useMemo(() => new Date(), [data]);
  const qLower = searchQuery.trim().toLowerCase();
  const matchesTodoQ = useCallback((t: TodoItem) => !qLower || `${t.text} ${t.details.join(" ")}`.toLowerCase().includes(qLower), [qLower]);
  const queue = useMemo(() => withoutProposalTodos(buildQueue(data.todos, domainScope, domains.ids, attention, now), visibleSessions), [data.todos, domainScope, domains.ids, attention, now, visibleSessions]);
  const queueUnfiltered = useMemo(() => (attention ? withoutProposalTodos(buildQueue(data.todos, domainScope, domains.ids, null, now), visibleSessions) : queue), [attention, data.todos, domainScope, domains.ids, now, queue, visibleSessions]);

  const att = useMemo(() => {
    const per = domains.scopeIds(domainScope).map((d) => attentionCounts(data.todos[d] ?? [], now));
    return { overdue: per.reduce((n, d) => n + d.overdue, 0), today: per.reduce((n, d) => n + d.today, 0) };
  }, [data.todos, domainScope, domains, now]);

  const awaitingRows = useMemo(() => (qLower ? queue.awaitingRows.filter((e) => matchesTodoQ(e.todo)) : queue.awaitingRows), [queue.awaitingRows, qLower, matchesTodoQ]);
  const filteredActiveRows = useMemo(() => (qLower ? queue.activeRows.filter((r) => matchesTodoQ(r.todo)) : queue.activeRows).slice().sort((a, b) => compareActiveEntities(a, b, groupBy, domains.ids, now)), [queue.activeRows, qLower, matchesTodoQ, groupBy, domains.ids, now]);
  const filteredTodoRows = useMemo(() => (qLower ? queue.todoRows.filter((e) => matchesTodoQ(e.todo)) : queue.todoRows).slice().sort((a, b) => (groupBy === "priority" ? compareTodosByPriority : compareOpenTodos)(a.todo, b.todo, now)), [queue.todoRows, qLower, matchesTodoQ, groupBy, now]);

  const todoGroups = useMemo(() => {
    if (groupBy === "urgency") return [{ id: "all", label: "", rows: filteredTodoRows }];
    const order = groupBy === "domain"
      ? domains.list.map((d) => ({ id: d.id, label: d.label, match: (t: TodoItem) => t.domain === d.id }))
      : [...["P0", "P1", "P2", "P3"].map((p) => ({ id: p, label: p, match: (t: TodoItem) => t.priority === p })), { id: "none", label: tc.noPriority, match: (t: TodoItem) => !["P0", "P1", "P2", "P3"].includes(t.priority ?? "") }];
    return order.map((g) => ({ id: g.id, label: g.label, rows: filteredTodoRows.filter((e) => g.match(e.todo)) })).filter((g) => g.rows.length > 0);
  }, [filteredTodoRows, groupBy, domains, tc]);

  // Nothing ever landed in this scope (no to-dos in any state): point at the next action instead of "inbox zero".
  const scopeBlank = useMemo(() => domains.scopeIds(domainScope).every((d) => (data.todos[d] ?? []).length === 0), [data.todos, domainScope, domains]);
  const snoozedAll = useMemo(() => buildSnoozed(data.todos, domainScope, domains.ids, now), [data.todos, domainScope, domains.ids, now]);
  const snoozedRows = useMemo(() => (qLower ? snoozedAll.filter((e) => matchesTodoQ(e.todo)) : snoozedAll), [snoozedAll, qLower, matchesTodoQ]);
  const doneAll = useMemo(() => buildDone(data.todos, domainScope, domains.ids, sessionDone, now), [data.todos, domainScope, domains.ids, sessionDone, now]);
  const doneRows = useMemo(() => (qLower ? doneAll.filter((e) => matchesTodoQ(e.todo)) : doneAll), [doneAll, qLower, matchesTodoQ]);

  const proposalRows = useMemo<ProposalEntity[]>(() =>
    visibleSessions
      .map((proposal): ProposalEntity => ({ kind: "proposal", key: proposalEntityKey(proposal), proposal, todo: proposal.todo_id ? (data.todos[proposal.domain] ?? []).find((t) => t.id === proposal.todo_id) ?? null : null }))
      .filter((e) => (!attention || (e.todo && matchesAttention(e.todo, attention, now))) && (!qLower || `${e.proposal.payload.title} ${e.proposal.payload.reason ?? ""} ${e.proposal.payload.repo_name} ${e.proposal.payload.prompt}`.toLowerCase().includes(qLower))),
    [visibleSessions, data.todos, attention, now, qLower]
  );

  const rows = useMemo<QueueEntity[]>(() =>
    segment === "snoozed" ? snoozedRows : segment === "done" ? doneRows
      : [...proposalRows, ...awaitingRows, ...filteredActiveRows, ...todoGroups.flatMap((g) => g.rows)],
    [segment, proposalRows, awaitingRows, filteredActiveRows, todoGroups, snoozedRows, doneRows]
  );

  const counts: Record<Segment, number> = {
    queue: visibleSessions.filter((p) => p.status === "pending_approval" || p.status === "failed").length + queueUnfiltered.awaitingRows.length + queueUnfiltered.activeRows.length + queueUnfiltered.todoRows.length,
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
    if (!rows.length) { if (selectedKey !== null) setSelectedKey(null); return; }
    const idx = selectedKey ? rows.findIndex((r) => r.key === selectedKey) : -1;
    if (idx >= 0) { lastIndexRef.current = idx; return; }
    if (selectedKey === null && (!autoSelectRef.current || !isWide)) return;
    setSelectedKey(rows[selectedKey ? Math.min(lastIndexRef.current, rows.length - 1) : 0].key);
  }, [rows, selectedKey, isWide]);

  const selected = useMemo(() => rows.find((r) => r.key === selectedKey) ?? null, [rows, selectedKey]);

  useEffect(() => {
    if (!selectedKey) return;
    listRef.current?.querySelector(`[data-key="${CSS.escape(selectedKey)}"]`)?.scrollIntoView({ block: "nearest" });
    detailRef.current?.scrollTo({ top: 0 });
  }, [selectedKey]);

  const select = useCallback((key: string | null) => { autoSelectRef.current = key !== null; setSelectedKey(key); }, []);
  const switchSegment = useCallback((seg: Segment) => { setSegment(seg); setSelectedKey(null); autoSelectRef.current = true; }, []);

  const isActionable = (e: QueueEntity) => e.kind !== "proposal" || e.proposal.status === "pending_approval" || e.proposal.status === "failed";

  const nextKeyAfter = (key: string) => {
    const i = rows.findIndex((r) => r.key === key);
    if (i < 0) return null;
    return rows.slice(i + 1).find(isActionable)?.key ?? rows.slice(0, i).find(isActionable)?.key ?? (rows[i + 1] ?? rows[i - 1])?.key ?? null;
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
    if (!keyboardEnabled || e.metaKey || e.ctrlKey || e.altKey || isEditable(e.target) || hasOpenOverlay()) return;
    const k = e.key;
    const lower = k.length === 1 ? k.toLowerCase() : k;
    if (k === "/") { e.preventDefault(); setSearchOpen(true); window.requestAnimationFrame(() => searchInputRef.current?.focus()); return; }
    if (lower === "j" || k === "ArrowDown" || lower === "k" || k === "ArrowUp") {
      if (!rows.length) return;
      e.preventDefault();
      const dir = lower === "j" || k === "ArrowDown" ? 1 : -1;
      const cur = selectedKey ? rows.findIndex((r) => r.key === selectedKey) : -1;
      select(rows[cur < 0 ? (dir > 0 ? 0 : rows.length - 1) : Math.max(0, Math.min(rows.length - 1, cur + dir))].key);
      return;
    }
    if (k >= "1" && k <= "3") { e.preventDefault(); switchSegment(SEGMENT_ORDER[Number(k) - 1]); return; }
    if (k === "Escape") { if (searchQuery || searchOpen) { setSearchQuery(""); setSearchOpen(false); } else if (selectedKey) select(null); return; }
    if (k === "Enter") { const tag = (e.target as HTMLElement | null)?.tagName; if (tag !== "BUTTON" && tag !== "A" && selected) { e.preventDefault(); detailRef.current?.focus(); } return; }
    if (!selected) return;
    if (selected.kind === "todo" && todoActions.busyKey !== todoKey(selected.todo)) {
      if (lower === "x") { e.preventDefault(); void toggleTodo(selected.todo, selected.key); }
      else if (lower === "l" && !selected.todo.done) { e.preventDefault(); void snoozeTodo(selected.todo, snoozePreset("tomorrow"), selected.key); }
    }
  };
  useEffect(() => { const h = (e: KeyboardEvent) => keyHandlerRef.current(e); window.addEventListener("keydown", h); return () => window.removeEventListener("keydown", h); }, []);

  const showDetailSheet = !isWide && selected !== null;
  const showDomainOnRow = domainScope === "all" && !(segment === "queue" && groupBy === "domain");
  const showPriorityOnRow = !(segment === "queue" && groupBy === "priority");
  const hasTodayQueueItems = proposalRows.length > 0 || awaitingRows.length > 0 || filteredActiveRows.length > 0 || filteredTodoRows.length > 0;
  const pendingSessionCount = proposalRows.filter((e) => e.proposal.status === "pending_approval" || e.proposal.status === "failed").length;

  const renderRow = (e: QueueEntity, opts: { showDomain: boolean; showPriority: boolean; seg?: Segment; layoutPrefix?: string }) => {
    const t = e.kind === "todo" ? e.todo : null;
    const fx = rowFx[e.key];
    return (
      <QueueRow
        key={e.key} e={e} now={now} segment={opts.seg ?? "queue"}
        selected={e.key === selectedKey} showDomain={opts.showDomain} showPriority={opts.showPriority}
        busy={Boolean((t && todoActions.busyKey === todoKey(t)) || fx)} onToggle={t ? () => void toggleTodo(t, e.key) : undefined} onSelect={select}
        codeMerged={Boolean(mergeHintFor(data, t)?.all_merged)} fx={fx}
        layoutId={opts.layoutPrefix ? `${opts.layoutPrefix}:${e.key}` : undefined}
        selectionRingId={`sel-${segment}-${domainScope}`}
      />
    );
  };

  const lastMobileSelectedRef = useRef<QueueEntity | null>(null);
  if (selected) lastMobileSelectedRef.current = selected;
  const detailEntity = isWide ? selected : (selected ?? lastMobileSelectedRef.current);

  const detail = (
    <DetailPane
      entity={detailEntity} now={now} domainScope={domainScope} data={data} detailRef={detailRef}
      onOpenMessage={onOpenMessage} onAskZeno={onAskZeno} onChanged={onChanged} onProposalUpdated={updateSessionProposal} onToast={onToast}
      onClose={isWide ? undefined : () => select(null)}
      actionBar={detailEntity && detailEntity.kind !== "proposal" ? (
        <ActionBar
          entity={detailEntity} segment={segment} busyTodo={todoActions.busyKey === todoKey(detailEntity.todo)}
          onToggle={(t) => void toggleTodo(t, detailEntity.key)} onSnooze={(t, s) => void snoozeTodo(t, s, detailEntity.key)} onDue={(t, d) => void todoActions.setDue(t, d)}
          onToast={onToast} onChanged={onChanged}
        />
      ) : null}
    />
  );

  return (
    <div ref={cockpitRef} className="flex h-full min-h-0 w-full flex-1 overflow-hidden bg-white">
      <section style={isWide ? { width: queueResize.width } : undefined} className={`@container flex h-full min-h-0 flex-col overflow-hidden bg-[#f3f2ed] ${isWide ? "shrink-0" : "w-full"}`}>
        <div className="flex shrink-0 items-start justify-between gap-2 px-4 pt-3.5 pb-3">
          <div className="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-1.5">
            <div className="flex h-7 min-w-0 items-center gap-2">
              <h1 className="truncate text-base font-semibold tracking-tight text-stone-900">{domainScope === "all" ? tc.title : domains.labelOf(domainScope)}</h1>
              <span className="shrink-0 text-xs tabular-nums text-stone-400 @max-[22rem]:hidden">{formatMonthDay(now)}</span>
            </div>
            {(att.overdue > 0 || att.today > 0) && (
              <div className="flex shrink-0 items-center gap-1.5">
                {att.overdue > 0 && <button type="button" onClick={() => onToggleAttention("overdue")} className={`inline-flex h-5 items-center rounded-full px-2 text-2xs font-medium tabular-nums transition ${attention === "overdue" ? "bg-rose-600 text-white" : "bg-rose-50 text-rose-700 hover:bg-rose-100"}`}>{tc.overdue(att.overdue)}</button>}
                {att.today > 0 && <button type="button" onClick={() => onToggleAttention("today")} className={`inline-flex h-5 items-center rounded-full px-2 text-2xs font-medium tabular-nums transition ${attention === "today" ? "bg-amber-600 text-white" : "bg-amber-50 text-amber-800 hover:bg-amber-100"}`}>{tc.dueToday(att.today)}</button>}
              </div>
            )}
          </div>
          <div className="flex h-7 shrink-0 items-center gap-0.5">
            <Tooltip content={tc.search} shortcut="/"><Button variant={searchOpen || searchQuery ? "soft" : "ghost"} size="icon-sm" onClick={() => setSearchOpen((v) => !(v && !searchQuery))} aria-label={tc.search} className={searchOpen || searchQuery ? "text-stone-900" : "text-stone-400"}><Search className="h-3.5 w-3.5" /></Button></Tooltip>
            <Tooltip content={tc.addTodo} shortcut="N"><Button variant="ghost" size="icon-sm" onClick={onOpenQuickAdd} aria-label={tc.addTodo} className="text-stone-400"><Plus className="h-3.5 w-3.5" /></Button></Tooltip>
            {segment === "queue" && <Select value={groupBy} onValueChange={setGroupBy} options={GROUP_BY_OPTIONS} aria-label={tc.groupByAria} triggerClassName="h-7 border-transparent bg-transparent px-1.5 text-stone-500 hover:border-transparent hover:bg-stone-200/60 hover:text-stone-900" />}
          </div>
        </div>

        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-stone-200/80 px-4">
          <div className="flex items-center gap-5" role="tablist">
            {SEGMENT_ORDER.map((seg, i) => {
              const active = segment === seg;
              return (
                <Tooltip key={seg} content={t.segment[seg]} shortcut={String(i + 1)}>
                  <button type="button" role="tab" aria-selected={active} onClick={() => switchSegment(seg)} className={`relative inline-flex items-center gap-1.5 pb-2 text-xs transition-colors duration-150 ${active ? "font-semibold text-stone-900" : "text-stone-500 hover:text-stone-800"}`}>
                    <span>{t.segment[seg]}</span>
                    {counts[seg] > 0 && <span className={`tabular-nums transition-colors duration-150 ${active ? "text-stone-600" : "text-stone-400"}`}>{counts[seg]}</span>}
                    {active && (
                      <motion.span
                        layoutId={`cockpit-tab-${tabUnderlineId}`}
                        transition={SPRING_SNAPPY}
                        aria-hidden="true"
                        className="pointer-events-none absolute inset-x-0 bottom-0 h-[2px] rounded-full bg-stone-900"
                      />
                    )}
                  </button>
                </Tooltip>
              );
            })}
          </div>
          {attention && segment === "queue" && (
            <button type="button" onClick={onClearAttention} className="zeno-badge-pop mb-1 inline-flex items-center gap-0.5 rounded-full bg-stone-200/80 px-2.5 py-0.5 text-xs font-medium leading-4 text-stone-700 transition hover:bg-stone-300/80 hover:text-stone-900">
              {tc.onlyShow(attention === "overdue")}<X className="h-3 w-3" />
            </button>
          )}
        </div>

        <Collapsible open={searchOpen || Boolean(searchQuery)} className="shrink-0">
          <div className="flex items-center gap-2 border-b border-stone-200/80 bg-[#eae9e3]/80 px-3.5 py-2">
            <Input
              ref={searchInputRef} size="sm" leftIcon={<Search className="h-3.5 w-3.5" />} clearable value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              onClear={() => { setSearchQuery(""); searchInputRef.current?.focus(); }}
              onKeyDown={(e) => { if (e.key === "Escape") { setSearchQuery(""); setSearchOpen(false); } }}
              placeholder={tc.searchPlaceholder} wrapperClassName="flex-1"
            />
          </div>
        </Collapsible>

        <motion.div ref={listRef} layoutScroll className="min-h-0 flex-1 overflow-y-auto">
          <LayoutGroup id={`cockpit-${segment}-${domainScope}`}>
          <div className="px-3.5 pt-2.5 pb-6">
            {segment === "queue" ? (
              <div className="space-y-4">
                {proposalRows.length > 0 && (
                  <QueueSection title={pendingSessionCount > 0 ? tc.sessionPending : tc.sessionCards} count={pendingSessionCount || proposalRows.length} accent="amber">
                    {proposalRows.map((e) => renderRow(e, { showDomain: domainScope === "all", showPriority: true, layoutPrefix: `q-${domainScope}` }))}
                  </QueueSection>
                )}
                {!hasTodayQueueItems ? (
                  qLower || attention ? (
                    <div className="zeno-detail-enter flex flex-col items-center justify-center gap-1.5 px-6 py-16 text-center">
                      <CheckCircle2 className="h-5 w-5 text-emerald-500/70" />
                      <p className="text-xs font-medium text-stone-600">{qLower ? tc.noMatch : tc.noneAttention(attention === "overdue")}</p>
                    </div>
                  ) : scopeBlank && proposalRows.length === 0 ? (
                    <FirstStepsEmpty onOpenQuickAdd={onOpenQuickAdd} />
                  ) : (
                    <InboxZeroCelebration scoped={domainScope !== "all"} />
                  )
                ) : (
                  <>
                    {awaitingRows.length > 0 && <QueueSection title={tc.awaitingDelivery} count={awaitingRows.length} accent="violet">{awaitingRows.map((e) => renderRow(e, { showDomain: domainScope === "all", showPriority: true, layoutPrefix: `q-${domainScope}` }))}</QueueSection>}
                    {filteredActiveRows.length > 0 && <QueueSection title={tc.inProgress} count={filteredActiveRows.length} accent="emerald">{filteredActiveRows.map((e) => renderRow(e, { showDomain: domainScope === "all", showPriority: true, layoutPrefix: `q-${domainScope}` }))}</QueueSection>}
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
              const emptyText = segment === "snoozed" ? tc.emptySnoozed(Boolean(qLower)) : tc.emptyDone(Boolean(qLower));
              return list.length === 0 ? <EmptyLine text={emptyText} /> : <div>{list.map((e) => renderRow(e, { seg: segment, showDomain: domainScope === "all", showPriority: segment === "snoozed" }))}</div>;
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

const ACCENT_DOT: Record<"amber" | "emerald" | "violet", string> = { amber: "bg-amber-500", emerald: "bg-emerald-500", violet: "bg-violet-500" };

function QueueSection({ title, count, accent, bodyClassName = "pt-1", children }: { title: string; count: number; accent?: keyof typeof ACCENT_DOT; bodyClassName?: string; children: ReactNode }) {
  return (
    <div>
      <div className="sticky top-0 z-10 -mx-3.5 flex items-center justify-between bg-[#f3f2ed]/92 px-4 py-1.5 backdrop-blur-md">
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

const EmptyLine = ({ text }: { text: string }) => <div className="px-4 py-8 text-center text-xs text-stone-400">{text}</div>;
const CircleIcon = ({ cls, children }: { cls: string; children: ReactNode }) => <span className={`flex h-5 w-5 items-center justify-center rounded-full ${cls}`}>{children}</span>;

function FirstStepsEmpty({ onOpenQuickAdd }: { onOpenQuickAdd: () => void }) {
  const te = useT().onboarding.empty;
  const step = "flex w-full items-center gap-2.5 rounded-xl px-3 py-2.5 text-left text-xs text-stone-600 ring-1 ring-stone-200/80 bg-white";
  return (
    <div className="zeno-stagger-up mx-auto flex max-w-sm flex-col items-center gap-3 px-4 py-12 text-center">
      <ZenoLogo size={40} initialReaction="curious" />
      <div className="space-y-0.5">
        <p className="text-sm font-semibold tracking-tight text-stone-800">{te.title}</p>
        <p className="text-xs leading-relaxed text-stone-400">{te.body}</p>
      </div>
      <div className="w-full space-y-1.5">
        <button type="button" onClick={onOpenQuickAdd} className={`${step} transition hover:ring-stone-300 hover:text-stone-900`}>
          <Plus className="h-3.5 w-3.5 shrink-0 text-stone-400" /><span className="min-w-0 flex-1">{te.quickAdd}</span><Kbd>N</Kbd>
        </button>
        <div className={step}>
          <Inbox className="h-3.5 w-3.5 shrink-0 text-stone-400" />
          <span className="min-w-0 flex-1">{te.dropFile} <code className="rounded bg-stone-100 px-1 py-0.5 font-mono text-2xs text-stone-700">inbox/wechat/queue/</code>{te.dropFileSuffix}</span>
        </div>
        <button type="button" onClick={() => settingsSectionRequest.emit("domains")} className={`${step} transition hover:ring-stone-300 hover:text-stone-900`}>
          <Settings2 className="h-3.5 w-3.5 shrink-0 text-stone-400" /><span className="min-w-0 flex-1">{te.configure}</span><ChevronRight className="h-3.5 w-3.5 shrink-0 text-stone-300" />
        </button>
      </div>
    </div>
  );
}

function InboxZeroCelebration({ scoped }: { scoped: boolean }) {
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
        <span aria-hidden="true" className="pointer-events-none absolute -inset-2 rounded-full bg-[radial-gradient(circle,rgba(246,206,130,0.28)_0%,rgba(246,206,130,0)_72%)]" />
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
  const cls = prio === "P0" ? "bg-rose-50 text-rose-600 font-semibold" : prio === "P1" ? "bg-amber-50 text-amber-700 font-semibold" : "bg-stone-100 text-stone-500 font-medium";
  return <span className={`shrink-0 rounded-full px-2 py-0.5 text-xs leading-4 ${cls}`}>{prio}</span>;
}

function DomainInline({ domain }: { domain: DomainId | null }) {
  const info = domainBadgeInfo(useDomains(), domain);
  return (
    <span className={`inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-xs font-medium leading-4 ${info.id ? DOM_CLS.chip : "bg-stone-100 text-stone-500"}`} style={info.id ? domStyle(info.color) : undefined}>
      <span className={`h-1.5 w-1.5 rounded-full ${info.id ? DOM_CLS.dot : "bg-stone-400"}`} /><span>{info.label}</span>
    </span>
  );
}

function QueueRow({ e, now, segment, selected, showDomain, showPriority, busy, onToggle, onSelect, codeMerged, fx, layoutId, selectionRingId }: {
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
    const st = p.status === "executing" ? { text: ts.creating, cls: "text-indigo-600" }
      : isExecuted && p.session_active ? { text: ts.sessionRunning, cls: "text-indigo-600" }
      : isExecuted ? { text: ts.created, cls: "text-emerald-600" }
      : isFailed ? { text: ts.createFailed, cls: "text-rose-600" }
      : isRejected ? { text: p.status === "expired" ? ts.expired : ts.cancelled, cls: "text-stone-400" } : null;
    rightSlot = isExecuted ? <CircleIcon cls="bg-emerald-50 text-emerald-600"><Check className="h-3 w-3 stroke-[2.5]" /></CircleIcon>
      : isFailed ? <CircleIcon cls="bg-rose-50 text-rose-500"><AlertCircle className="h-3 w-3" /></CircleIcon>
      : isRejected ? <CircleIcon cls="bg-stone-100 text-stone-400"><X className="h-3 w-3 stroke-[2.5]" /></CircleIcon>
      : <CircleIcon cls="bg-indigo-50 text-indigo-600"><Terminal className="h-3 w-3" /></CircleIcon>;
    meta = (
      <>
        <CardTimeInline meta={todo?.due ? todoLine1Time(todo, now, "queue") : null} />
        {p.payload.repo_name && <span className="inline-flex min-w-0 max-w-[160px] items-center gap-1 truncate text-stone-500"><FolderGit2 className="h-3 w-3 shrink-0 text-stone-400" /><span className="truncate">{p.payload.repo_name}</span></span>}
        {st && <span className={`shrink-0 font-medium ${st.cls}`}>{st.text}</span>}
        {showDomain && <DomainInline domain={p.domain} />}
        {showPriority && todo?.priority && <PriorityPill prio={todo.priority} />}
        {p.created_by === "auto_triage" && !isRejected && <span className="shrink-0 text-2xs font-medium text-violet-600">{ts.autoDrafted}</span>}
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
          {showNew && <span className="shrink-0 text-2xs font-semibold text-indigo-500">{tt.cockpit.new}</span>}
          {showMerged && <Tooltip content={tt.cockpit.mergedTip}><span className="shrink-0 cursor-default text-2xs font-medium text-emerald-600">{tt.cockpit.merged}</span></Tooltip>}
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
      className={`relative grid transition-[grid-template-rows,opacity,margin] duration-[190ms] ease-[cubic-bezier(0.23,1,0.32,1)] motion-reduce:transition-none ${rowZ} ${isLeaving ? "pointer-events-none mb-0 grid-rows-[0fr] opacity-0" : "mb-2 last:mb-0 grid-rows-[1fr] opacity-100"}`}
    >
      <div className={isLeaving ? "min-h-0 overflow-hidden" : "min-h-0"}>
        <div
          data-key={e.key} onClick={() => onSelect(e.key)} style={domStyle(accentColor)}
          className={`group relative cursor-pointer scroll-my-12 rounded-[16px] px-3.5 py-2.5 text-left transition-[background-color,box-shadow,transform,opacity] duration-150 ease-out ${leaveTransform} ${
            dim ? "bg-white/75 hover:bg-white/95" : "bg-white"
          } ${
            selected ? "" : "ring-1 ring-stone-900/[0.045] shadow-[0_1px_2px_rgba(28,25,23,0.03),0_2px_8px_rgba(28,25,23,0.02)] hover:ring-stone-900/[0.1] hover:shadow-[0_3px_10px_rgba(28,25,23,0.06)]"
          }`}
        >
          {selected && !isLeaving && (
            <motion.span
              layoutId={selectionRingId}
              transition={SPRING_SNAPPY}
              onLayoutAnimationComplete={() => setRingGliding(false)}
              aria-hidden="true"
              className="pointer-events-none absolute inset-0 z-20 rounded-[16px] ring-[1.5px] ring-[color:color-mix(in_srgb,var(--dom)_60%,transparent)] shadow-[0_4px_16px_-2px_rgba(28,25,23,0.09),0_1px_4px_color-mix(in_srgb,var(--dom)_14%,transparent)]"
            />
          )}
          <div className={`relative z-10 flex items-start gap-2.5 transition-opacity duration-150 ${dim ? "opacity-75 group-hover:opacity-100" : ""}`}>
            <div className="flex min-w-0 flex-1 items-stretch gap-2.5">
              <span aria-hidden="true" className={`my-[3px] shrink-0 rounded-full transition-all duration-200 ${selected ? "w-[3.5px]" : "w-[3px]"} ${mutedBar ? "bg-stone-300" : DOM_CLS.dot}`} />
              <div className="min-w-0 flex-1">
                <div className={`line-clamp-2 text-sm leading-[1.42] tracking-[-0.01em] transition-colors duration-150 ${done ? "font-medium text-stone-400 line-through" : "font-semibold text-stone-900"}`}>{title}</div>
                {meta && <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs leading-[1.35] text-stone-400">{meta}</div>}
              </div>
            </div>
            {rightSlot && <div className="mt-0.5 shrink-0">{rightSlot}</div>}
          </div>
        </div>
      </div>
    </motion.div>
  );
}
