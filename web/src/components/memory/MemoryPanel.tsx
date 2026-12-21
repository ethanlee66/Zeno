import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Archive, Calendar, Check, ChevronDown, ChevronRight, FileText,
  HelpCircle, History, Pencil, Plus, RotateCcw, Scissors, Search, X,
} from "lucide-react";
import { searchHistoryIndex } from "../../api";
import { useDomains } from "../../domains";
import { editMemory, fetchMemoryFacts } from "../../memoryApi";
import { useT, type Messages } from "../../i18n";
import {
  ENTITY_KINDS, FACT_KINDS,
  type EntityKind, type FactKind, type MemoryEditRequest, type MemoryFact, type MemoryFactsResponse, type MemoryPage, type MemoryTarget,
} from "../../memoryTypes";
import type { HistorySearchHit } from "../../types";
import { errMsg } from "../../utils/common";
import { renderInlineRich } from "../../utils/richText";
import { isMacPlatform } from "../../utils/shortcuts";
import type { ToastFn } from "../../utils/useTodoActions";
import { Badge, Button, Calendar as DateCalendar, Checkbox, Input, Popover, PopoverContent, PopoverTrigger, Select, Skeleton, Switch, Textarea, Tooltip, useConfirm } from "../ui";

const GLOBAL = "global";
type MemoryMessages = Messages["memory"];
const CHANNELS = ["all", "wechat", "feishu", "main_chat", "todo", "memory", "notes"] as const;

/** Kinds that must stay in the domain file (always injected); the backend refuses to split them. */
const STANDING: (FactKind | null)[] = ["pref", "rule", "commit", "conflict"];

interface Draft { text: string; kind: FactKind; until: string; }
const EMPTY_DRAFT: Draft = { text: "", kind: "fact", until: "" };
interface SplitDraft { title: string; entity: EntityKind; summary: string; }
const EMPTY_SPLIT: SplitDraft = { title: "", entity: "person", summary: "" };

const factKey = (f: MemoryFact, i: number) => `${f.target}:${f.archived ? "a" : "l"}:${f.id ?? `#${i}`}`;
const splittable = (f: MemoryFact) => !!f.id && f.editable && !f.archived && !f.page && !f.link && !STANDING.includes(f.kind);

const THIS_YEAR = String(new Date().getFullYear());
const shortDate = (d: string) => (d.startsWith(`${THIS_YEAR}-`) ? d.slice(5) : d);

function ExpiryDatePicker({ value, label, clearLabel, onChange }: {
  value: string; label: string; clearLabel: string; onChange: (v: string) => void;
}) {
  const [open, setOpen] = useState(false);
  return (
    <div className="flex items-center gap-1">
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild>
          <Button variant={value ? "secondary" : "ghost"} size="sm" className={value ? "font-mono tabular-nums" : "text-stone-500"} aria-label={label}>
            <Calendar className="h-3.5 w-3.5" />{value || label}
          </Button>
        </PopoverTrigger>
        <PopoverContent align="start" className="w-[272px]">
          <DateCalendar value={value} onChange={(d) => { onChange(d); setOpen(false); }} />
        </PopoverContent>
      </Popover>
      {value && (
        <Button variant="ghost" size="icon-xs" aria-label={clearLabel} onClick={() => onChange("")}>
          <X className="h-3.5 w-3.5" />
        </Button>
      )}
    </div>
  );
}

/** Strip raw filenames / backticks from markdown section headers so group titles stay human-readable. */
function cleanSectionName(raw: string): string {
  return raw
    .replace(/[（(]\s*`?[A-Za-z0-9_.-]+\.md`?\s*[）)]/g, "") // i18n-ignore: strips full-width parens in file headers
    .replace(/`([^`]+)`/g, "$1")
    .trim();
}

function formatGroupTitle(tm: MemoryMessages, target: MemoryTarget, section: string, archived: boolean, isGlobal: boolean): string {
  if (archived) return tm.panel.archivedGroup;
  const cleaned = cleanSectionName(section || "");
  if (!isGlobal) return cleaned || tm.panel.unsectioned;
  if (target === "decisions") {
    if (!cleaned || /^(decisions?\s*log|决策记录)$/i.test(cleaned)) return tm.labels.target.decisions; // i18n-ignore: matches section headers in memory files
    return tm.panel.decisionsWith(cleaned);
  }
  if (target === "memory") return cleaned || tm.labels.target.memory;
  if (target === "soul") {
    if (!cleaned || /^(人格与红线|soul)$/i.test(cleaned)) return tm.labels.target.soul; // i18n-ignore: matches section headers in memory files
    return tm.panel.soulWith(cleaned);
  }
  return cleaned || tm.labels.target[target];
}

/** Hide kind pill when the parent group header already expresses the same category. */
function isRedundantKind(kind: FactKind | null, groupTitle: string, target: MemoryTarget): boolean {
  if (!kind || kind === "conflict") return true;
  // Group titles come from (Chinese) section headers in the memory files, plus their English UI labels.
  if (kind === "pref" && /偏好|习惯|preference/i.test(groupTitle)) return true; // i18n-ignore: matches memory-file section headers
  if (kind === "rule" && (target === "decisions" || /规则|红线|决策|rule|red line/i.test(groupTitle))) return true; // i18n-ignore: matches memory-file section headers
  if (kind === "fact" && /基本档案|档案|profile/i.test(groupTitle)) return true; // i18n-ignore: matches memory-file section headers
  if (kind === "person" && /人物|people|person/i.test(groupTitle)) return true; // i18n-ignore: matches memory-file section headers
  if (kind === "project" && /项目|project/i.test(groupTitle)) return true; // i18n-ignore: matches memory-file section headers
  return false;
}

interface PipeRecord { date: string; actor: string; main: string; detail?: string; }

/** Parse table-like decision log lines such as `2026-12-03 | System | main | detail`. */
function parsePipeRecord(text: string): PipeRecord | null {
  if (!/^\d{4}-\d{2}-\d{2}\s*\|/.test(text)) return null;
  const parts: string[] = [];
  let cur = "", inCode = false;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (ch === "`") { inCode = !inCode; cur += ch; }
    else if (ch === "|" && !inCode) { parts.push(cur.trim()); cur = ""; }
    else cur += ch;
  }
  parts.push(cur.trim());
  if (parts.length < 3) return null;
  const [date, actor, main, ...rest] = parts;
  if (!main) return null;
  const detail = rest.filter(Boolean).join(" · ");
  return { date, actor, main, detail: detail || undefined };
}

function buildMetaTooltip(tm: MemoryMessages, f: MemoryFact): string {
  const lines: string[] = [];
  if (f.seen) lines.push(tm.panel.metaSeen(f.seen));
  if (f.until) lines.push(tm.panel.metaUntil(f.until));
  if (f.by) lines.push(tm.panel.metaBy(tm.labels.factOrigin[f.by]));
  if (f.kind) lines.push(tm.panel.metaKind(tm.labels.factKind[f.kind]));
  if (f.id) lines.push(tm.panel.metaId(f.id));
  return lines.join("\n");
}

/** Owner view of one scope's memory: browse, filter/search (including cross-month history), edit, add, archive/restore. */
export function MemoryPanel({ onToast }: { onToast: ToastFn }) {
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
  const [picked, setPicked] = useState<string[]>([]);
  const [split, setSplit] = useState<SplitDraft>(EMPTY_SPLIT);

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
    catch (err) { onToast(errMsg(err, tp.loadFailed)); setData(null); }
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
    const hay = [f.text, f.section, f.id ? `mem:${f.id}` : "", f.kind ? tm.labels.factKind[f.kind] : ""].join(" ").toLowerCase();
    return hay.includes(trimmedQuery);
  }, [trimmedQuery, historyMode, tm]);

  // Live entity-page lines are shown under their page (index line or the unindexed-pages group), not in the section list.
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

  const groups = useMemo(() => {
    const out: { key: string; title: string; archived: boolean; target: MemoryTarget; facts: [MemoryFact, number][] }[] = [];
    (data?.facts ?? []).forEach((f, i) => {
      if (f.page && !f.archived) return;
      const linkedMatches = !!(f.link && (pageFacts.get(f.link)?.length ?? 0) > 0);
      if (!matchesQuery(f) && !linkedMatches) return;
      const title = formatGroupTitle(tm, f.target, f.section, f.archived, isGlobal);
      const key = `${f.archived}:${title}`;
      const g = out.find((x) => x.key === key) ?? (out.push({ key, title, archived: f.archived, target: f.target, facts: [] }), out[out.length - 1]);
      g.facts.push([f, i]);
    });
    return out.sort((a, b) => Number(a.archived) - Number(b.archived));
  }, [data, isGlobal, matchesQuery, pageFacts, tm]);

  async function runHistorySearch(overrideQuery?: string, overrideChannel?: string) {
    const q = (overrideQuery ?? query).trim();
    if (!q || searchingHistory) return;
    setHistoryMode(true);
    setSearchingHistory(true);
    try {
      const domain = isGlobal ? "all" : scope;
      const res = await searchHistoryIndex({ domain, q, channel: overrideChannel ?? historyChannel, limit: 20 });
      setHistoryHits(res.hits ?? []);
    } catch (err) { onToast(errMsg(err, tp.historyFailed)); }
    finally { setSearchingHistory(false); }
  }

  async function run(key: string, req: Omit<MemoryEditRequest, "scope">, done: string) {
    if (busy) return false;
    setBusy(key);
    try {
      const res = await editMemory({ scope, ...req });
      onToast(res.warnings?.length ? tp.withWarnings(done, res.warnings) : done);
      await load();
      return true;
    } catch (err) { onToast(errMsg(err, tp.writeFailed)); return false; }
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
    if (!title || picked.length === 0) return;
    const req: Omit<MemoryEditRequest, "scope"> = { action: "split", ids: picked, title, kind: split.entity, text: split.summary.trim() || undefined };
    if (await run("split", req, tp.splitDone(picked.length, title))) { setPicked([]); setSplit(EMPTY_SPLIT); }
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

  const togglePage = (key: string) => setOpenPages((o) => (o.includes(key) ? o.filter((k) => k !== key) : [...o, key]));
  const pageOf = (key: string): MemoryPage | undefined => data?.pages?.find((p) => p.key === key);
  const pageOver = (p?: MemoryPage) => !!p && !!data?.page_max_chars && p.chars > data.page_max_chars;

  // The default normal pool has no memory of its own: its facts live in the global scope.
  const pool = domains.list.find((d) => d.is_default && d.isolation === "normal");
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
          onValueChange={(v) => { setScope(v); setEditing(null); setPicked([]); setHistoryHits(null); }}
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
          <>
            <Tooltip content={tp.historyTip}>
              <Button
                variant="secondary"
                size="md"
                onClick={() => {
                  setHistoryMode(true);
                  if (query.trim()) void runHistorySearch(query);
                }}
              >
                <History className="h-3.5 w-3.5" />{tp.history}
              </Button>
            </Tooltip>

            <div className="ml-auto flex items-center gap-2.5">
              <Switch checked={showArchived} onCheckedChange={setShowArchived} label={tp.showArchived} />
              <Tooltip content={tp.helpTip}>
                <span className="inline-flex h-8 w-8 cursor-default items-center justify-center rounded-lg text-stone-400 transition hover:bg-stone-100 hover:text-stone-600">
                  <HelpCircle className="h-3.5 w-3.5" />
                </span>
              </Tooltip>
              <Button
                variant={composerOpen ? "soft" : "primary"}
                size="md"
                onClick={() => setComposerOpen((v) => !v)}
              >
                {composerOpen ? <X className="h-3.5 w-3.5" /> : <Plus className="h-3.5 w-3.5" />}
                {composerOpen ? tp.collapse : tp.new}
              </Button>
            </div>
          </>
        )}
      </div>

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
      {!historyMode && picked.length > 0 && (
        <div className="sticky top-0 z-10 space-y-2 rounded-xl border border-indigo-200 bg-indigo-50/95 p-3 backdrop-blur">
          <p className="text-xs text-stone-600">{tp.splitPicked(picked.length)}</p>
          <div className="flex flex-wrap items-center gap-2">
            <Select size="sm" triggerClassName="w-24" value={split.entity} onValueChange={(v) => setSplit({ ...split, entity: v as EntityKind })} options={ENTITY_OPTIONS} />
            <div className="w-36"><Input size="sm" className="h-7 text-xs" value={split.title} onChange={(e) => setSplit({ ...split, title: e.target.value })} placeholder={tp.entityName} aria-label={tp.entityTitleAria} /></div>
            <div className="min-w-40 flex-1"><Input size="sm" className="h-7 text-xs" value={split.summary} onChange={(e) => setSplit({ ...split, summary: e.target.value })} placeholder={tp.summaryPlaceholder} aria-label={tp.summaryAria} /></div>
            <Button variant="ghost" size="sm" onClick={() => setPicked([])}><X className="h-3.5 w-3.5" />{tc.cancel}</Button>
            <Button variant="primary" size="sm" loading={busy === "split"} disabled={!split.title.trim() || (busy !== null && busy !== "split")} onClick={() => void splitPicked()}>
              <Scissors className="h-3.5 w-3.5" />{tp.splitToPage}
            </Button>
          </div>
        </div>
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
          {groups.map((g) => {
            const groupAllReadOnly = g.facts.length > 0 && g.facts.every(([f]) => !f.editable);
            return (
              <div key={g.key} className="space-y-1.5">
                <div className="flex items-center gap-2 px-0.5">
                  <h4 className={`text-xs font-medium ${g.archived ? "text-stone-400" : "text-stone-500"}`}>
                    {g.title}
                    <span className="ml-1.5 tabular-nums text-stone-400">{g.facts.length}</span>
                  </h4>
                  {groupAllReadOnly && (
                    <Tooltip content={tp.groupReadOnlyTip}>
                      <span className="cursor-default rounded-md bg-stone-100 px-2 py-0.5 text-xs font-medium leading-4 text-stone-500">{tp.readOnly}</span>
                    </Tooltip>
                  )}
                </div>
                <div className={`divide-y divide-stone-100 overflow-hidden rounded-xl border ${g.archived ? "border-stone-200/70 bg-stone-50/60" : "border-stone-200/80 bg-white"}`}>
                  {g.facts.map(([f, i]) => factRow(f, i, g.title, groupAllReadOnly))}
                </div>
              </div>
            );
          })}

          {unindexed.length > 0 && (
            <div className="space-y-1.5">
              <h4 className="px-0.5 text-xs font-medium text-stone-500">
                {tp.unindexedPages}<span className="ml-1.5 tabular-nums text-stone-400">{unindexed.length}</span>
              </h4>
              <div className="space-y-2">
                {unindexed.map((p) => (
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
      <div className="mt-2 space-y-2 border-l-2 border-indigo-100 pl-3">
        {summary && <p className="text-xs text-stone-500">{renderInlineRich(summary)}</p>}
        {rows.length === 0 ? (
          <p className="text-xs text-stone-400">{tp.pageEmpty}</p>
        ) : (
          <div className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/70 bg-white">
            {rows.map(([f, i]) => factRow(f, i, pageOf(key)?.title ?? "", false))}
          </div>
        )}
      </div>
    );
  }

  function factRow(f: MemoryFact, i: number, groupTitle: string, groupAllReadOnly: boolean) {
    const key = factKey(f, i);
    const isEditing = editing?.key === key;
    // Global `memory` lines (the default pool's people / projects) split into global entity pages too.
    const canSplit = (!isGlobal || f.target === "memory") && splittable(f);
    const pipe = !isEditing ? parsePipeRecord(f.text) : null;
    const showKind = !isRedundantKind(f.kind, groupTitle, f.target);
    const showInbound = f.by === "inbound";
    const hasSecondaryMeta = f.conflict || (f.expired && !f.archived) || showKind || showInbound || (!!f.until && !f.expired) || f.src.length > 0 || (!!f.page && f.archived);
    const showDateOnRight = !!f.seen && (!pipe || pipe.date !== f.seen);
    const metaTooltip = buildMetaTooltip(tm, f);

    return (
      <div key={key} className={`group px-3.5 py-2.5 transition-colors ${f.conflict ? "bg-amber-50/70" : f.archived ? "opacity-75 hover:bg-stone-100/50" : "hover:bg-stone-50/70"}`}>
        {isEditing && editing ? (
          <div className="space-y-2">
            <Textarea
              rows={2}
              value={editing.draft.text}
              onChange={(e) => setEditing({ key, draft: { ...editing.draft, text: e.target.value } })}
              onKeyDown={(e) => {
                if ((e.metaKey || e.ctrlKey) && e.key === "Enter" && editing.draft.text.trim()) { e.preventDefault(); void saveEdit(f, key); }
                if (e.key === "Escape") setEditing(null);
              }}
            />
            <div className="flex flex-wrap items-center gap-2">
              <Select size="sm" triggerClassName="w-22" value={editing.draft.kind} onValueChange={(v) => setEditing({ key, draft: { ...editing.draft, kind: v as FactKind } })} options={KIND_OPTIONS} />
              <ExpiryDatePicker value={editing.draft.until} label={tp.until} clearLabel={tp.clearUntil} onChange={(until) => setEditing({ key, draft: { ...editing.draft, until } })} />
              <div className="ml-auto flex items-center gap-1.5">
                <Button variant="ghost" size="sm" onClick={() => setEditing(null)}><X className="h-3.5 w-3.5" />{tc.cancel}</Button>
                <Button variant="primary" size="sm" loading={busy === key} disabled={!editing.draft.text.trim()} onClick={() => void saveEdit(f, key)}><Check className="h-3.5 w-3.5" />{tc.save}</Button>
              </div>
            </div>
          </div>
        ) : (
          <div className="flex items-start gap-2.5">
            {canSplit && f.id && (
              <Checkbox className="mt-1" checked={picked.includes(f.id)} disabled={busy !== null} aria-label={tp.pickToSplit}
                onCheckedChange={(on) => setPicked((p) => (on ? [...p, f.id as string] : p.filter((x) => x !== f.id)))} />
            )}

            <div className="min-w-0 flex-1 space-y-1">
              {pipe ? (
                <div className="space-y-0.5">
                  <div className={`text-sm leading-relaxed break-words ${f.archived ? "text-stone-500" : "text-stone-800"}`}>
                    <span className="mr-2 font-mono text-xs tabular-nums text-stone-400">{pipe.date}</span>
                    {pipe.actor && !/^system$/i.test(pipe.actor) && (
                      <span className="mr-2 rounded-md bg-stone-100 px-2 py-0.5 text-xs font-medium leading-4 text-stone-500">{pipe.actor}</span>
                    )}
                    {renderInlineRich(pipe.main)}
                  </div>
                  {pipe.detail && (
                    <div className="text-xs leading-relaxed text-stone-500 break-words">{renderInlineRich(pipe.detail)}</div>
                  )}
                </div>
              ) : (
                <div className={`text-sm leading-relaxed break-words ${f.archived ? "text-stone-500" : "text-stone-800"}`}>
                  {renderInlineRich(f.text)}
                </div>
              )}

              {hasSecondaryMeta && (
                <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                  {f.conflict && <Badge tone="warn">{tp.needsRuling}</Badge>}
                  {f.expired && !f.archived && <Badge tone="danger">{tp.expired}</Badge>}
                  {showKind && f.kind && (
                    <span className="rounded-md bg-indigo-50/80 px-2 py-0.5 text-xs font-medium leading-4 text-indigo-600">
                      {tm.labels.factKind[f.kind]}
                    </span>
                  )}
                  {showInbound && <span className="text-2xs text-amber-700">{tp.fromOthers}</span>}
                  {f.until && !f.expired && <span className="text-2xs tabular-nums text-stone-400">{tp.untilShort(shortDate(f.until))}</span>}
                  {f.src.length > 0 && (
                    <Tooltip content={f.src.join("\n")}>
                      <span className="cursor-default text-2xs text-stone-400 underline decoration-dotted underline-offset-2">
                        {tp.evidence(f.src.length)}
                      </span>
                    </Tooltip>
                  )}
                  {f.page && f.archived && <span className="text-2xs text-stone-400">{tp.fromPage(f.page)}</span>}
                </div>
              )}

              {f.link && !f.archived && (
                <div className="pt-1">
                  {pageToggle(f.link, tp.entityPage)}
                  {openPages.includes(f.link) && pageBody(f.link)}
                </div>
              )}
            </div>

            {/* Right metadata + subtle hover actions */}
            <div className="flex shrink-0 items-center gap-1.5 pt-0.5">
              {showDateOnRight && (
                <Tooltip content={metaTooltip}>
                  <button
                    type="button"
                    onClick={() => { if (f.id) copyId(f.id); }}
                    className={`font-mono text-2xs tabular-nums text-stone-400 transition ${f.id ? "hover:text-stone-600" : "cursor-default"}`}
                  >
                    {shortDate(f.seen!)}
                  </button>
                </Tooltip>
              )}

              {f.editable ? (
                <div className={`flex items-center gap-0.5 transition-opacity ${busy === key ? "opacity-100" : "opacity-100 sm:opacity-0 sm:group-hover:opacity-100 sm:group-focus-within:opacity-100"}`}>
                  {!f.archived && (
                    <Tooltip content={tc.edit}>
                      <Button variant="ghost" size="icon-xs" aria-label={tc.edit} disabled={busy !== null}
                        onClick={() => setEditing({ key, draft: { text: f.text, kind: f.kind ?? "fact", until: f.until ?? "" } })}>
                        <Pencil className="h-3.5 w-3.5" />
                      </Button>
                    </Tooltip>
                  )}
                  <Tooltip content={f.archived ? tp.restoreTip : tp.archiveTip}>
                    <Button variant="ghost" size="icon-xs" aria-label={f.archived ? tp.restore : tp.archive} loading={busy === key} disabled={busy !== null && busy !== key}
                      onClick={() => void archiveOrRestore(f, key)}>
                      {f.archived ? <RotateCcw className="h-3.5 w-3.5" /> : <Archive className="h-3.5 w-3.5" />}
                    </Button>
                  </Tooltip>
                </div>
              ) : !groupAllReadOnly && (
                <Tooltip content={tp.rowReadOnlyTip}>
                  <span className="cursor-default rounded-md bg-stone-100 px-2 py-0.5 text-xs font-medium leading-4 text-stone-500">{tp.readOnly}</span>
                </Tooltip>
              )}
            </div>
          </div>
        )}
      </div>
    );
  }
}
