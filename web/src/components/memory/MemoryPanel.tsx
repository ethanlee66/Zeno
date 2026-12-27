import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, ChevronRight, FileText, History, Plus, Scissors, Search, X } from "lucide-react";
import { searchHistoryIndex } from "../../api";
import { useDomains } from "../../domains";
import { editLearnedHabit, editMemory, fetchMemoryFacts } from "../../memoryApi";
import { useT } from "../../i18n";
import {
  ENTITY_KINDS, FACT_KINDS,
  type EntityKind, type FactKind, type LearnedHabit, type LearnedHabitsResponse, type MemoryEditRequest, type MemoryFact, type MemoryFactsResponse, type MemoryPage, type MemoryTarget,
} from "../../memoryTypes";
import type { HistorySearchHit } from "../../types";
import { errMsg } from "../../utils/common";
import { renderInlineRich } from "../../utils/richText";
import { isMacPlatform } from "../../utils/shortcuts";
import type { ToastFn } from "../../utils/useTodoActions";
import { Badge, Button, Input, SegmentedControl, Select, Skeleton, Textarea, Tooltip, useConfirm } from "../ui";
import { ExpiryDatePicker } from "./ExpiryDatePicker";
import { buildGroups, factKey, habitKey, shortKind, splittable, type GroupId, type MemoryRowItem } from "./memoryGroups";
import { MemoryMoreMenu } from "./MemoryMoreMenu";
import { FactRow, HabitRow, type Draft } from "./MemoryRow";

const GLOBAL = "global";
const CHANNELS = ["all", "wechat", "feishu", "slack", "main_chat", "todo", "memory", "notes"] as const;

const EMPTY_DRAFT: Draft = { text: "", kind: "fact", until: "" };
interface SplitDraft { title: string; entity: EntityKind; summary: string; }
const EMPTY_SPLIT: SplitDraft = { title: "", entity: "person", summary: "" };

/** Owner view of one scope's memory: browse by meaning, filter/search (including cross-month history), edit, add,
 *  archive/restore, and undo what Zeno learned on its own (`habits`, loaded by the parent). */
export function MemoryPanel({ habits, onHabitsChanged, onToast }: {
  habits: LearnedHabitsResponse["domains"]; onHabitsChanged: () => Promise<void>; onToast: ToastFn;
}) {
  const domains = useDomains();
  const tm = useT().memory;
  const tc = useT().common;
  const tp = tm.panel;
  const { confirm, dialog } = useConfirm();
  const KIND_OPTIONS = FACT_KINDS.map((k) => ({ value: k, label: tm.labels.factKind[k] }));
  const GLOBAL_TARGET_OPTIONS = (["memory", "decisions", "soul"] as const).map((t) => ({ value: t, label: tm.labels.target[t] }));
  const ENTITY_OPTIONS = ENTITY_KINDS.map((k) => ({ value: k, label: tm.labels.entity[k] }));
  const CHANNEL_OPTIONS = CHANNELS.map((c) => ({ value: c, label: c === "todo" ? tp.channels.todoArchive : tp.channels[c] }));
  const channelLabel = (c: string) => (c in tp.channels ? tp.channels[c as keyof typeof tp.channels] : c);
  const [scope, setScope] = useState(GLOBAL);
  const [showArchived, setShowArchived] = useState(false);
  const [data, setData] = useState<MemoryFactsResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [editing, setEditing] = useState<{ key: string; draft: Draft } | null>(null);
  const [composerOpen, setComposerOpen] = useState(false);
  const [draft, setDraft] = useState<Draft>(EMPTY_DRAFT);
  const [addTarget, setAddTarget] = useState<MemoryTarget>("memory");
  const [openPages, setOpenPages] = useState<string[]>([]);
  const [openRows, setOpenRows] = useState<string[]>([]);
  const [filter, setFilter] = useState<GroupId | "all">("all");
  const [splitMode, setSplitMode] = useState(false);
  const [picked, setPicked] = useState<string[]>([]);
  const [split, setSplit] = useState<SplitDraft>(EMPTY_SPLIT);
  // Habits undone here stay in place until the scope changes, so a wrong click is easy to put right.
  const [undone, setUndone] = useState<{ domain: string; ids: string[]; order: string[] } | null>(null);

  // Unified search: live local filter + optional cross-month FTS5 history mode.
  const [query, setQuery] = useState("");
  const [historyMode, setHistoryMode] = useState(false);
  const [historyChannel, setHistoryChannel] = useState("all");
  const [searchingHistory, setSearchingHistory] = useState(false);
  const [historyHits, setHistoryHits] = useState<HistorySearchHit[] | null>(null);
  const composerRef = useRef<HTMLTextAreaElement | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try { setData(await fetchMemoryFacts(scope, showArchived)); }
    catch (err) { onToast(errMsg(err, tp.loadFailed), { tone: "error" }); setData(null); }
    finally { setLoading(false); }
  }, [scope, showArchived, onToast, tp]);

  useEffect(() => { void load(); }, [load]);

  useEffect(() => {
    if (composerOpen) {
      requestAnimationFrame(() => composerRef.current?.focus());
    }
  }, [composerOpen]);

  const isGlobal = scope === GLOBAL;
  const trimmedQuery = query.trim().toLowerCase();

  const matchesQuery = useCallback((f: MemoryFact) => {
    if (!trimmedQuery || historyMode) return true;
    const hay = [f.text, f.section, f.id ? `mem:${f.id}` : "", f.kind ? tm.labels.factKind[f.kind] : "", shortKind(tm.labels.shortKind, f)].join(" ").toLowerCase();
    return hay.includes(trimmedQuery);
  }, [trimmedQuery, historyMode, tm]);

  // Live entity-page lines are shown under their page (index line or the unindexed-pages group), not in the groups.
  const pageFacts = useMemo(() => {
    const out = new Map<string, [MemoryFact, number][]>();
    (data?.facts ?? []).forEach((f, i) => {
      if (f.page && !f.archived && matchesQuery(f)) out.set(f.page, [...(out.get(f.page) ?? []), [f, i]]);
    });
    return out;
  }, [data, matchesQuery]);

  const unindexed = useMemo(() => {
    const linked = new Set((data?.facts ?? []).filter((f) => f.link && !f.archived).map((f) => f.link));
    return (data?.pages ?? []).filter((p) => {
      if (linked.has(p.key)) return false;
      if (!trimmedQuery || historyMode) return true;
      return `${p.title} ${p.summary}`.toLowerCase().includes(trimmedQuery) || (pageFacts.get(p.key)?.length ?? 0) > 0;
    });
  }, [data, trimmedQuery, historyMode, pageFacts]);

  // The default normal pool has no memory of its own: its facts live in the global scope, and so do its habits here.
  const pool = domains.list.find((d) => d.is_default && d.isolation === "normal");
  const habitDomain = isGlobal ? pool?.id : scope;
  const kept = undone && undone.domain === habitDomain ? undone : null;
  const scopeHabits = habits.find((d) => d.domain === habitDomain)?.habits ?? [];
  const isListed = (h: LearnedHabit) => h.state === "active" || !!kept?.ids.includes(h.id);
  // The backend sorts by last change; the remembered order keeps an undone habit where it was.
  const listedHabits = scopeHabits.filter(isListed);
  if (kept) listedHabits.sort((a, b) => kept.order.indexOf(a.id) - kept.order.indexOf(b.id));
  const habitMatches = (h: LearnedHabit) => !trimmedQuery || historyMode || `${h.text} ${tm.labels.shortKind.habit}`.toLowerCase().includes(trimmedQuery);
  const otherHabits = isGlobal
    ? habits.filter((d) => d.domain !== habitDomain).map((d) => ({ ...d, active: d.habits.filter((h) => h.state === "active").length })).filter((d) => d.active > 0)
    : [];

  const listedFacts = (data?.facts ?? []).map((f, i): [MemoryFact, number] => [f, i])
    .filter(([f]) => (!f.page || f.archived) && (matchesQuery(f) || (!!f.link && (pageFacts.get(f.link)?.length ?? 0) > 0)));
  const groups = buildGroups(listedFacts, listedHabits.filter(habitMatches), showArchived ? scopeHabits.filter((h) => !isListed(h) && habitMatches(h)) : []);
  const filterGroups = groups.filter((g) => g.id !== "archived");
  const activeFilter = filterGroups.length > 1 && filterGroups.some((g) => g.id === filter) ? filter : "all";
  const shownGroups = activeFilter === "all" ? groups : groups.filter((g) => g.id === activeFilter);
  const shownUnindexed = activeFilter === "all" || activeFilter === "known" ? unindexed : [];

  // Global `memory` lines (the default pool's people / projects) split into global entity pages too.
  const canSplit = (f: MemoryFact) => (!isGlobal || f.target === "memory") && splittable(f);
  const splittableIds = (data?.facts ?? []).filter(canSplit).map((f) => f.id);
  const pickedIds = picked.filter((id) => splittableIds.includes(id));

  function endSplit() { setSplitMode(false); setPicked([]); setSplit(EMPTY_SPLIT); }

  function changeScope(next: string) {
    setScope(next);
    setData(null); setLoading(true);
    setEditing(null); setHistoryHits(null); setOpenRows([]); setFilter("all"); setUndone(null);
    endSplit();
  }

  async function runHistorySearch(overrideQuery?: string, overrideChannel?: string) {
    const q = (overrideQuery ?? query).trim();
    if (!q || searchingHistory) return;
    setHistoryMode(true);
    setSearchingHistory(true);
    try {
      const domain = isGlobal ? "all" : scope;
      const res = await searchHistoryIndex({ domain, q, channel: overrideChannel ?? historyChannel, limit: 20 });
      setHistoryHits(res.hits ?? []);
    } catch (err) { onToast(errMsg(err, tp.historyFailed), { tone: "error" }); }
    finally { setSearchingHistory(false); }
  }

  async function run(key: string, req: Omit<MemoryEditRequest, "scope">, done: string) {
    if (busy) return false;
    setBusy(key);
    try {
      const res = await editMemory({ scope, ...req });
      onToast(res.warnings?.length ? tp.withWarnings(done, res.warnings) : done, res.warnings?.length ? { tone: "warning" } : undefined);
      await load();
      return true;
    } catch (err) { onToast(errMsg(err, tp.writeFailed), { tone: "error" }); return false; }
    finally { setBusy(null); }
  }

  async function saveEdit(f: MemoryFact, key: string) {
    if (!editing || !f.id) return;
    const { text, kind, until } = editing.draft;
    if (await run(key, { action: "replace", target: f.target, id: f.id, text, kind, until }, tp.updated)) setEditing(null);
  }

  async function archiveOrRestore(f: MemoryFact, key: string) {
    if (!f.id) return;
    const restore = f.archived;
    const ok = await confirm(restore
      ? { title: tp.restoreTitle, description: tp.restoreDesc, confirmText: tp.restore }
      : { title: tp.archiveTitle, description: tp.archiveDesc, confirmText: tp.archive });
    if (ok) await run(key, { action: restore ? "restore" : "archive", target: f.target, id: f.id }, restore ? tp.restored : tp.archived);
  }

  async function splitPicked() {
    const title = split.title.trim();
    if (!title || pickedIds.length === 0) return;
    const req: Omit<MemoryEditRequest, "scope"> = { action: "split", ids: pickedIds, title, kind: split.entity, text: split.summary.trim() || undefined };
    if (await run("split", req, tp.splitDone(pickedIds.length, title))) endSplit();
  }

  async function editHabit(h: LearnedHabit, action: "undo" | "restore") {
    if (busy || !habitDomain) return;
    setBusy(habitKey(h));
    try {
      await editLearnedHabit(habitDomain, h.id, action);
      onToast(action === "undo" ? tm.habits.undone : tm.habits.restored);
      if (action === "undo") {
        setUndone({ domain: habitDomain, ids: [...(kept?.ids ?? []), h.id], order: listedHabits.map((x) => x.id) });
      }
    } catch (err) { onToast(errMsg(err, tm.habits.failed), { tone: "error" }); }
    finally { await onHabitsChanged(); setBusy(null); }
  }

  async function add() {
    const text = draft.text.trim();
    if (!text) return;
    const req: Omit<MemoryEditRequest, "scope"> = { action: "append", text, kind: draft.kind, until: draft.until || undefined, target: isGlobal ? addTarget : undefined };
    if (await run("add", req, tp.added)) {
      setDraft(EMPTY_DRAFT);
      setComposerOpen(false);
    }
  }

  function copyId(id: string) {
    void navigator.clipboard?.writeText(`mem:${id}`).then(
      () => onToast(tp.copied(id)),
      () => onToast(`mem:${id}`),
    );
  }

  const toggleRow = (key: string) => setOpenRows((o) => (o.includes(key) ? o.filter((k) => k !== key) : [...o, key]));
  const togglePage = (key: string) => setOpenPages((o) => (o.includes(key) ? o.filter((k) => k !== key) : [...o, key]));
  const pageOf = (key: string): MemoryPage | undefined => data?.pages?.find((p) => p.key === key);
  const pageOver = (p?: MemoryPage) => !!p && !!data?.page_max_chars && p.chars > data.page_max_chars;

  const scopeOptions = [
    { value: GLOBAL, label: pool ? tm.globalWithPool(pool.label) : tm.global },
    ...domains.list.filter((d) => d.id !== pool?.id).map((d) => ({ value: d.id, label: d.label })),
  ];
  const overBudget = data && !isGlobal && data.chars > data.max_chars;

  return (
    <div className="space-y-3.5">
      {dialog}

      {/* Unified top toolbar */}
      <div className="flex flex-wrap items-center gap-2">
        <Select
          size="md"
          triggerClassName="min-w-24 max-w-44"
          value={scope}
          onValueChange={changeScope}
          options={scopeOptions}
        />

        <div className="min-w-44 flex-1">
          <Input
            size="sm"
            value={query}
            leftIcon={<Search className="h-3.5 w-3.5" />}
            clearable
            onClear={() => { setQuery(""); if (historyMode) setHistoryHits(null); }}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => { if (e.key === "Enter" && historyMode) void runHistorySearch(); }}
            placeholder={historyMode ? tp.historyPlaceholder(isGlobal) : tp.filterPlaceholder}
          />
        </div>

        {historyMode ? (
          <>
            <Select
              size="md"
              triggerClassName="w-28"
              value={historyChannel}
              onValueChange={(v) => { setHistoryChannel(v); if (query.trim()) void runHistorySearch(query, v); }}
              options={CHANNEL_OPTIONS}
            />
            <Button variant="primary" size="md" loading={searchingHistory} disabled={!query.trim()} onClick={() => void runHistorySearch()}>
              {tp.search}
            </Button>
            <Button variant="ghost" size="md" onClick={() => { setHistoryMode(false); setHistoryHits(null); }}>
              <X className="h-3.5 w-3.5" />{tp.backToMemory}
            </Button>
          </>
        ) : (
          <div className="ml-auto flex items-center gap-2">
            <MemoryMoreMenu
              showArchived={showArchived}
              onShowArchived={(on) => { setShowArchived(on); if (on) setFilter("all"); }}
              onHistory={() => { setHistoryMode(true); if (query.trim()) void runHistorySearch(query); }}
              onSplit={splittableIds.length > 0 ? () => setSplitMode(true) : undefined}
            />
            <Button
              variant={composerOpen ? "soft" : "primary"}
              size="md"
              onClick={() => setComposerOpen((v) => !v)}
            >
              {composerOpen ? <X className="h-3.5 w-3.5" /> : <Plus className="h-3.5 w-3.5" />}
              {composerOpen ? tp.collapse : tp.new}
            </Button>
          </div>
        )}
      </div>

      {!historyMode && filterGroups.length > 1 && (
        <div className="overflow-x-auto">
          <SegmentedControl
            className="w-max"
            value={activeFilter}
            onChange={setFilter}
            options={[
              { value: "all", label: tc.all, count: filterGroups.reduce((n, g) => n + g.rows.length, 0) },
              ...filterGroups.map((g) => ({ value: g.id, label: tp.groups[g.id], count: g.rows.length })),
            ]}
          />
        </div>
      )}

      {/* Domain character budget indicator */}
      {!historyMode && data && !isGlobal && (
        <div className="flex items-center justify-end text-xs">
          <span className={`tabular-nums ${overBudget ? "font-medium text-rose-600" : "text-stone-400"}`}>
            {tp.budget(data.chars, data.max_chars, !!overBudget)}
          </span>
        </div>
      )}

      {/* Collapsible add-memory composer */}
      {!historyMode && composerOpen && (
        <div className="space-y-2.5 rounded-xl border border-stone-200 bg-stone-50/60 p-3">
          <Textarea
            ref={composerRef}
            rows={2}
            value={draft.text}
            onChange={(e) => setDraft({ ...draft, text: e.target.value })}
            onKeyDown={(e) => {
              if ((e.metaKey || e.ctrlKey) && e.key === "Enter" && draft.text.trim()) { e.preventDefault(); void add(); }
              if (e.key === "Escape") setComposerOpen(false);
            }}
            placeholder={(isGlobal ? tp.globalPlaceholder : tp.domainPlaceholder)(isMacPlatform(window.zenoDesktop?.platform) ? "⌘" : "Ctrl+")}
          />
          <div className="flex flex-wrap items-center gap-2">
            {isGlobal && (
              <Select size="sm" triggerClassName="w-28" value={addTarget} onValueChange={(v) => setAddTarget(v as MemoryTarget)} options={GLOBAL_TARGET_OPTIONS} />
            )}
            <Select size="sm" triggerClassName="w-22" value={draft.kind} onValueChange={(v) => setDraft({ ...draft, kind: v as FactKind })} options={KIND_OPTIONS} />
            <ExpiryDatePicker value={draft.until} label={tp.until} clearLabel={tp.clearUntil} onChange={(until) => setDraft({ ...draft, until })} />
            {isGlobal && <span className="hidden text-2xs text-stone-400 md:inline">{tp.globalWarn}</span>}
            <div className="ml-auto flex items-center gap-1.5">
              <Button variant="ghost" size="sm" onClick={() => { setComposerOpen(false); setDraft(EMPTY_DRAFT); }}>{tc.cancel}</Button>
              <Button variant="primary" size="sm" loading={busy === "add"} disabled={!draft.text.trim() || (busy !== null && busy !== "add")} onClick={() => void add()}>
                <Check className="h-3.5 w-3.5" />{tc.add}
              </Button>
            </div>
          </div>
        </div>
      )}

      {/* Batch entity-page split bar */}
      {!historyMode && splitMode && (
        <div className="sticky top-11 z-10 space-y-2 rounded-xl border border-indigo-200 bg-indigo-50/95 p-3 backdrop-blur">
          <p className="text-xs text-stone-600">{pickedIds.length > 0 ? tp.splitPicked(pickedIds.length) : tp.splitHint}</p>
          <div className="flex flex-wrap items-center gap-2">
            <Select size="sm" triggerClassName="w-24" value={split.entity} onValueChange={(v) => setSplit({ ...split, entity: v as EntityKind })} options={ENTITY_OPTIONS} />
            <div className="w-36"><Input size="sm" className="h-7 text-xs" value={split.title} onChange={(e) => setSplit({ ...split, title: e.target.value })} placeholder={tp.entityName} aria-label={tp.entityTitleAria} /></div>
            <div className="min-w-40 flex-1"><Input size="sm" className="h-7 text-xs" value={split.summary} onChange={(e) => setSplit({ ...split, summary: e.target.value })} placeholder={tp.summaryPlaceholder} aria-label={tp.summaryAria} /></div>
            <Button variant="ghost" size="sm" onClick={endSplit}><X className="h-3.5 w-3.5" />{tc.cancel}</Button>
            <Button variant="primary" size="sm" loading={busy === "split"} disabled={!split.title.trim() || pickedIds.length === 0 || (busy !== null && busy !== "split")} onClick={() => void splitPicked()}>
              <Scissors className="h-3.5 w-3.5" />{tp.splitToPage}
            </Button>
          </div>
        </div>
      )}

      {!historyMode && !trimmedQuery && otherHabits.length > 0 && (activeFilter === "all" || activeFilter === "agreements") && (
        <p className="px-0.5 text-xs text-stone-500">
          {tp.otherHabits}
          {otherHabits.map((d, i) => (
            <Fragment key={d.domain}>
              {i > 0 && " · "}
              <button type="button" className="rounded underline decoration-stone-300 underline-offset-2 hover:text-stone-900" onClick={() => changeScope(d.domain)}>
                {d.label} {d.active}
              </button>
            </Fragment>
          ))}
        </p>
      )}

      {/* Full-text cross-month history search results */}
      {historyMode ? (
        <div className="space-y-2">
          {searchingHistory ? (
            <div className="space-y-2"><Skeleton className="h-14 w-full rounded-xl" /><Skeleton className="h-14 w-full rounded-xl" /></div>
          ) : historyHits === null ? (
            <div className="rounded-xl border border-dashed border-stone-200 bg-stone-50/50 px-4 py-8 text-center text-xs text-stone-500">
              {tp.historyHint}
            </div>
          ) : historyHits.length === 0 ? (
            <div className="rounded-xl border border-dashed border-stone-200 bg-stone-50/50 px-4 py-8 text-center text-xs text-stone-500">
              {tp.historyEmpty}
            </div>
          ) : (
            <div className="divide-y divide-stone-100 overflow-hidden rounded-xl border border-stone-200/80 bg-white">
              {historyHits.map((hit) => (
                <div key={hit.doc_id} className="space-y-1 px-3.5 py-2.5 transition-colors hover:bg-stone-50/60">
                  <div className="flex flex-wrap items-center gap-1.5 text-xs text-stone-500">
                    <Badge tone="neutral">{channelLabel(hit.channel)}</Badge>
                    <Badge tone="neutral">{hit.domain === "all" ? tm.global : (domains.byId[hit.domain]?.short_label ?? hit.domain)}</Badge>
                    <span className="font-medium text-stone-800">{hit.title || hit.sender}</span>
                    <span className="ml-auto font-mono text-2xs tabular-nums text-stone-400">{hit.ts}</span>
                  </div>
                  <p className="text-xs leading-relaxed text-stone-700">{hit.snippet}</p>
                </div>
              ))}
            </div>
          )}
        </div>
      ) : loading && !data ? (
        <div className="space-y-2"><Skeleton className="h-16 w-full rounded-xl" /><Skeleton className="h-16 w-full rounded-xl" /></div>
      ) : groups.length === 0 && unindexed.length === 0 ? (
        <div className="space-y-2 rounded-xl border border-dashed border-stone-200 bg-stone-50/50 px-4 py-8 text-center text-xs text-stone-500">
          <p>{trimmedQuery ? tp.noMatch(query.trim()) : tp.emptyScope}</p>
          {trimmedQuery && (
            <Button variant="secondary" size="sm" onClick={() => void runHistorySearch(query)}>
              <History className="h-3.5 w-3.5" />{tp.searchHistory(query.trim())}
            </Button>
          )}
        </div>
      ) : (
        <div className="space-y-4">
          {shownGroups.map((g) => (
            <div key={g.id} className="space-y-1.5">
              <div className="flex flex-wrap items-baseline gap-x-2 px-0.5 text-xs">
                <h4 className={`font-medium ${g.id === "archived" ? "text-stone-500" : "text-stone-700"}`}>
                  {tp.groups[g.id]}
                  <span className="ml-1.5 font-normal tabular-nums text-stone-400">{g.rows.length}</span>
                </h4>
                {g.id in tp.groupHints && <span className="text-stone-400">{tp.groupHints[g.id as keyof typeof tp.groupHints]}</span>}
              </div>
              <div className={`divide-y divide-stone-100 overflow-hidden rounded-xl border ${g.id === "archived" ? "border-stone-200/70 bg-stone-50/60" : "border-stone-200/80 bg-white"}`}>
                {g.rows.map(renderRow)}
              </div>
            </div>
          ))}

          {shownUnindexed.length > 0 && (
            <div className="space-y-1.5">
              <h4 className="px-0.5 text-xs font-medium text-stone-500">
                {tp.unindexedPages}<span className="ml-1.5 tabular-nums text-stone-400">{shownUnindexed.length}</span>
              </h4>
              <div className="space-y-2">
                {shownUnindexed.map((p) => (
                  <div key={p.key} className="space-y-2 rounded-xl border border-amber-200/90 bg-amber-50/40 px-3.5 py-2.5">
                    {pageToggle(p.key, `${tm.labels.entity[p.entity]} · ${p.title}`)}
                    {openPages.includes(p.key) && pageBody(p.key)}
                  </div>
                ))}
              </div>
            </div>
          )}

          {trimmedQuery && (
            <div className="flex justify-center pt-1">
              <Button variant="ghost" size="sm" className="text-stone-500" onClick={() => void runHistorySearch(query)}>
                <History className="h-3.5 w-3.5" />{tp.notFoundSearchHistory(query.trim())}
              </Button>
            </div>
          )}
        </div>
      )}
    </div>
  );

  function pageToggle(key: string, label: string) {
    const p = pageOf(key);
    const open = openPages.includes(key);
    return (
      <Tooltip content={tp.pagePathTip(key)}>
        <button type="button" className="inline-flex items-center gap-1 text-xs text-indigo-700 hover:text-indigo-900" onClick={() => togglePage(key)}>
          {open ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
          <FileText className="h-3.5 w-3.5" />
          <span className="font-medium">{label}</span>
          {p ? (
            <span className={`tabular-nums ${pageOver(p) ? "text-rose-600" : "text-stone-400"}`}>
              {tp.pageStats(p.facts, `${p.chars}${data?.page_max_chars ? `/${data.page_max_chars}` : ""}`)}
            </span>
          ) : (
            <span className="text-rose-600">{tp.pageMissing}</span>
          )}
        </button>
      </Tooltip>
    );
  }

  function pageBody(key: string) {
    const rows = pageFacts.get(key) ?? [];
    const summary = pageOf(key)?.summary;
    return (
      <div className="space-y-2 border-l-2 border-indigo-100 pl-3">
        {summary && <p className="text-xs text-stone-500">{renderInlineRich(summary)}</p>}
        {rows.length === 0 ? (
          <p className="text-xs text-stone-400">{tp.pageEmpty}</p>
        ) : (
          <div className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/70 bg-white">
            {rows.map(([fact, index]) => renderRow({ type: "fact", fact, index }))}
          </div>
        )}
      </div>
    );
  }

  function renderRow(row: MemoryRowItem) {
    const key = row.type === "habit" ? habitKey(row.habit) : factKey(row.fact, row.index);
    const shared = { open: openRows.includes(key), onToggle: () => toggleRow(key), splitMode, saving: busy === key, disabled: busy !== null };
    if (row.type === "habit") return <HabitRow key={key} habit={row.habit} {...shared} onEdit={(action) => void editHabit(row.habit, action)} />;

    const f = row.fact;
    const id = f.id;
    const link = f.archived ? undefined : f.link;
    return (
      <FactRow
        key={key} fact={f} {...shared}
        pick={id && canSplit(f) ? {
          checked: picked.includes(id), disabled: busy !== null,
          onChange: (on) => setPicked((p) => (on ? [...p, id] : p.filter((x) => x !== id))),
        } : undefined}
        draft={editing?.key === key ? editing.draft : null}
        onDraft={(d) => setEditing(d && { key, draft: d })}
        onSave={() => void saveEdit(f, key)}
        onArchiveOrRestore={() => void archiveOrRestore(f, key)}
        onCopyId={copyId}
        pageToggle={link && pageToggle(link, tp.entityPage)}
        pageBody={link && openPages.includes(link) && pageBody(link)}
      />
    );
  }
}
