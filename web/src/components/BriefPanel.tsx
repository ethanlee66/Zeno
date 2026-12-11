import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  ArrowRight, CalendarClock, CheckCircle2, ChevronLeft, ChevronRight,
  Code2, FileText, Filter, GitBranch, MessageSquareText, Radar, Sparkles, Users,
} from "lucide-react";
import { fetchBriefFile } from "../api";
import { settingsSectionRequest } from "../configBus";
import { DOM_CLS, domStyle, useDomains, type DomainRegistry } from "../domains";
import { tr, useT } from "../i18n";
import type {
  BriefData, BriefDecision, BriefEngineeringItem, BriefFyiItem, BriefHorizonItem, BriefMetric,
  BriefRadarItem, BriefSourceStatus, BriefStructured, DomainId, DomainScope, TodoItem,
} from "../types";
import { briefEntityKey, linkBriefTodos } from "../utils/cockpit";
import { useCopyFeedback } from "../utils/common";
import { renderInlineRich } from "../utils/richText";
import { isSnoozedNow } from "../utils/todoMeta";
import { MarkdownBody } from "./MarkdownBody";
import { Badge, Button, Collapsible, CopyIcon, Select, Tooltip, type BadgeTone } from "./ui";

// `label` / `action` are getters so they follow the active locale.
const decisionMeta = (d: BriefDecision, cls: string, activeBtn: string) => ({
  get label() { return tr().brief.decision[d].label; },
  get action() { return tr().brief.decision[d].action; },
  cls, activeBtn,
});
export const DECISION_META: Record<BriefDecision, { readonly label: string; readonly action: string; cls: string; activeBtn: string }> = {
  approved: decisionMeta("approved", "bg-emerald-50 text-emerald-700", "border-emerald-600 bg-emerald-600 text-white hover:bg-emerald-700 hover:border-emerald-700"),
  rejected: decisionMeta("rejected", "bg-rose-50 text-rose-700", "border-rose-600 bg-rose-600 text-white hover:bg-rose-700 hover:border-rose-700"),
  later: decisionMeta("later", "bg-stone-100 text-stone-600", "border-stone-700 bg-stone-700 text-white hover:bg-stone-800 hover:border-stone-800"),
};

export type OpenMessageFn = (domain: DomainId, id: string) => void;

export function domainBadgeInfo(domains: DomainRegistry, domain: string | null | undefined, fallbackTag = "") {
  const id = domains.resolve(domain) ?? domains.resolve(fallbackTag);
  return id ? { id, label: domains.shortOf(id), color: domains.colorOf(id) } : { id: null, label: fallbackTag || domain || tr().brief.general, color: null };
}

const prioBadgeCls = (p: string) =>
  p === "P0" ? "bg-rose-50 text-rose-700 ring-1 ring-inset ring-rose-200"
    : p === "P1" ? "bg-amber-50 text-amber-700 ring-1 ring-inset ring-amber-200"
    : "bg-stone-100 text-stone-500";

const statusDotCls = (status: string, neutralDefault = false) =>
  status === "error" ? "bg-rose-500" : status === "warn" ? "bg-amber-500" : status === "ok" || !neutralDefault ? "bg-emerald-500" : "bg-stone-300";

function scopeByDomain<T extends { domain: DomainId | null }>(
  items: T[] | undefined, domains: DomainRegistry, scope: DomainScope,
  opts?: { includeNull?: boolean; fallback?: (item: T) => string | undefined }
): T[] {
  const list = items ?? [];
  if (scope === "all") return list;
  return list.filter((it) => {
    const d = it.domain ? domains.resolve(it.domain) ?? it.domain : opts?.fallback ? domains.resolve(opts.fallback(it)) : null;
    return (opts?.includeNull && d === null) || d === scope;
  });
}

const EMPTY_STRUCTURED: BriefStructured = {
  version: 2, kind: "daily", title: "", generated_at: "", headline: "", takeaways: [],
  stats: { pending_triage: 0, new_todos: 0, closed_todos: 0, filtered_noise: 0, noise_ratio: "" },
  focus: [], sources: [], fyi: [], radar: [], horizon: [], engineering: [], domains: [], ai_ready: [], inferred: true,
};

interface BriefOverviewProps {
  brief: BriefData; domainScope: DomainScope; onOpenMessage: OpenMessageFn; compact?: boolean;
  todos?: Record<DomainId, TodoItem[]>; onGoToToday?: () => void;
  onAskZeno?: (launch: { domain: DomainScope; title?: string; initialPrompt?: string }) => void;
  /** Archive entry to open on mount (e.g. `2026-12-09.md`); ignored when it isn't in the archive list, so the latest shows. */
  initialFile?: string;
}

export function BriefOverview({ brief, domainScope, onOpenMessage, compact = false, todos, onGoToToday, onAskZeno, initialFile }: BriefOverviewProps) {
  const domains = useDomains();
  const tt = useT(), t = tt.brief;
  const [showRaw, setShowRaw] = useState(false);
  const copyRaw = useCopyFeedback(1500);
  const [selectedFile, setSelectedFile] = useState("");
  const [loadedBrief, setLoadedBrief] = useState<(BriefData & { is_weekly?: boolean }) | null>(null);
  const [loadingFile, setLoadingFile] = useState(false);
  const [noiseOpen, setNoiseOpen] = useState(false);

  const archiveOptions = useMemo(() => {
    const seen = new Set<string>();
    const add = (list: string[] | undefined, fmt: (f: string) => string) =>
      (list ?? []).filter((f) => f && !seen.has(f) && Boolean(seen.add(f))).map((f) => ({ value: f, label: fmt(f) }));
    return [...add(brief.history, (f) => t.archiveDaily(f.replace(/\.md$/, ""))), ...add(brief.weekly_history, (f) => t.archiveWeekly(f.replace(/^weekly-|\.md$/g, "")))];
  }, [brief.history, brief.weekly_history, t]);

  const openedInitialRef = useRef(false);
  useEffect(() => {
    if (compact || openedInitialRef.current) return;
    openedInitialRef.current = true;
    if (initialFile && initialFile !== brief.filename && archiveOptions.some((o) => o.value === initialFile)) void handleSelectFile(initialFile);
    // Mount-only: the target is fixed for this instance (the modal remounts per open).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => { if (selectedFile && selectedFile === brief.filename) setLoadedBrief(null); }, [brief.filename, selectedFile]);
  const activeBrief = !compact && selectedFile && loadedBrief && loadedBrief.filename === selectedFile ? loadedBrief : brief;

  async function handleSelectFile(nextFile: string) {
    setSelectedFile(nextFile);
    if (!nextFile || nextFile === brief.filename) { setLoadedBrief(null); return; }
    setLoadingFile(true);
    try { setLoadedBrief(await fetchBriefFile(nextFile)); }
    catch { setLoadedBrief(null); }
    finally { setLoadingFile(false); }
  }

  const isWeekly = !compact && (Boolean((activeBrief as { is_weekly?: boolean }).is_weekly) || (activeBrief.filename || selectedFile || "").startsWith("weekly-"));
  const structured = activeBrief.structured ?? EMPTY_STRUCTURED;

  const livePendingTriage = useMemo(() => {
    const scoped = (activeBrief.triage_items ?? []).filter((it) => domainScope === "all" || it.domain === domainScope);
    const links = todos ? linkBriefTodos(scoped, todos) : new Map<string, TodoItem>();
    const now = new Date();
    const pending = scoped.filter((it) => {
      if (it.decision) return false;
      const linked = links.get(briefEntityKey(it)) ?? null;
      return !linked || (!linked.done && !linked.rejected && !isSnoozedNow(linked, now) && linked.section_key !== "active");
    });
    return { total: scoped.length, pending: pending.length, high: pending.filter((it) => it.priority === "P0" || it.priority === "P1").length };
  }, [activeBrief.triage_items, domainScope, todos]);

  const { sources, focus, fyi, radar, horizon, engineering, aiReady, scopedDomains } = useMemo(() => ({
    sources: scopeByDomain(structured.sources, domains, domainScope, { includeNull: true }),
    focus: scopeByDomain(structured.focus, domains, domainScope),
    fyi: scopeByDomain(structured.fyi, domains, domainScope),
    radar: scopeByDomain(structured.radar, domains, domainScope),
    horizon: scopeByDomain(structured.horizon, domains, domainScope),
    engineering: scopeByDomain(structured.engineering, domains, domainScope),
    aiReady: scopeByDomain(structured.ai_ready, domains, domainScope),
    scopedDomains: scopeByDomain(structured.domains, domains, domainScope, { includeNull: true, fallback: (s) => s.label }),
  }), [structured, domains, domainScope]);

  const quietDomains = useMemo(() => (domainScope !== "all" ? [] : scopedDomains.filter((s) => s.status === "quiet" && !s.highlights.length && !(s.filtered?.count ?? 0))), [scopedDomains, domainScope]);
  const scopedFilteredDomains = useMemo(() => scopedDomains.filter((s) => s.filtered && (s.filtered.count > 0 || s.filtered.groups.length > 0)), [scopedDomains]);
  const totalFilteredCount = domainScope === "all" && structured.stats?.filtered_noise != null
    ? structured.stats.filtered_noise : scopedFilteredDomains.reduce((acc, d) => acc + (d.filtered?.count ?? 0), 0);
  const topFilteredPreview = useMemo(
    () => scopedFilteredDomains.flatMap((d) => d.filtered?.groups ?? []).slice().sort((a, b) => b.count - a.count).slice(0, 3).map((g) => (g.count > 0 ? `${g.chat} ${g.count}` : g.chat)).join(" · "),
    [scopedFilteredDomains]
  );

  const emptyState = (
    <div className="zeno-detail-enter flex flex-col items-start gap-2 py-8">
      <div className="flex items-center gap-2 text-sm font-semibold text-stone-800"><Sparkles className="h-3.5 w-3.5 text-indigo-500" />{tt.onboarding.empty.briefTitle}</div>
      <p className="max-w-md text-xs leading-relaxed text-stone-500">{tt.onboarding.empty.briefBody}</p>
      <Button variant="secondary" size="sm" onClick={() => settingsSectionRequest.emit("status")}>{tt.onboarding.empty.briefAction}<ArrowRight className="h-3 w-3" /></Button>
    </div>
  );
  const kindLabel = isWeekly ? t.kinds.weekly : t.kinds[structured.kind] ?? t.kinds.daily;
  const isWeeklyProse = isWeekly && !showRaw && Boolean(activeBrief.raw) && !fyi.length && !radar.length && !horizon.length;

  const intelligenceBody = (
    <div className={compact ? "space-y-4" : "space-y-5"}>
      {!compact && !isWeekly && livePendingTriage.pending > 0 && onGoToToday && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-indigo-200/75 bg-indigo-50/55 px-4 py-2.5">
          <div className="flex items-center gap-2 text-xs text-indigo-950">
            <Sparkles className="h-3.5 w-3.5 shrink-0 text-indigo-600" />
            <span>{t.pendingPrefix}<strong className="font-semibold">{livePendingTriage.pending}</strong>{t.pendingSuffix}{livePendingTriage.high > 0 && <span className="ml-1 text-indigo-700">{t.pendingHigh(livePendingTriage.high)}</span>}</span>
          </div>
          <Button variant="secondary" size="xs" onClick={onGoToToday}>{t.goToToday}<ArrowRight className="h-3 w-3" /></Button>
        </div>
      )}

      {(structured.headline || (structured.takeaways?.length ?? 0) > 0 || sources.length > 0) && (
        <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4 sm:p-5">
          {structured.headline && (
            <div className="space-y-2">
              <div className="text-xs font-semibold uppercase tracking-wider text-stone-400">{t.headline}</div>
              <p className="text-base font-medium leading-relaxed text-stone-900">{structured.headline}</p>
            </div>
          )}
          {(structured.takeaways?.length ?? 0) > 0 && (
            <ul className="space-y-1 border-t border-stone-100 pt-2.5 text-xs leading-relaxed text-stone-600">
              {structured.takeaways!.map((tk, idx) => <li key={idx} className="flex items-start gap-2"><span className="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-stone-300" /><span>{tk}</span></li>)}
            </ul>
          )}
          {sources.length > 0 && (
            <div className={`flex flex-wrap items-center gap-1.5 ${structured.headline || (structured.takeaways?.length ?? 0) > 0 ? "border-t border-stone-100 pt-3" : ""}`}>
              {sources.map((src, i) => <SourcePill key={`${src.label}-${i}`} src={src} />)}
            </div>
          )}
        </section>
      )}

      {focus.length > 0 && (
        <section className="space-y-2.5 rounded-xl border border-amber-200/80 bg-amber-50/40 p-4">
          <div className="flex items-center gap-2"><Sparkles className="h-3.5 w-3.5 text-amber-600" /><h2 className="text-xs font-semibold uppercase tracking-wide text-amber-900">{t.topFocus}</h2><Badge tone="warn">{focus.length}</Badge></div>
          <ol className="space-y-2">
            {focus.map((f, idx) => {
              const dInfo = domainBadgeInfo(domains, f.domain);
              return (
                <li key={idx} className="flex items-start gap-2.5 text-sm">
                  <span className="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-md bg-amber-600 font-mono text-2xs font-bold text-white">{idx + 1}</span>
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Badge color={dInfo.color ?? undefined}>{dInfo.label}</Badge>
                      {f.priority && <span className={`rounded-md px-2 py-0.5 text-xs font-semibold leading-4 ${prioBadgeCls(f.priority)}`}>{f.priority}</span>}
                      <span className="font-semibold text-stone-900">{f.title}</span>
                    </div>
                    {f.reason && <p className="text-xs leading-relaxed text-stone-600">{f.reason}</p>}
                  </div>
                  {dInfo.id && f.source_ids.length > 0 && <SourceContextChip domain={dInfo.id} id={f.source_ids[0]} onOpenMessage={onOpenMessage} />}
                </li>
              );
            })}
          </ol>
        </section>
      )}

      {fyi.length > 0 && <FyiSection items={fyi} domains={domains} onOpenMessage={onOpenMessage} />}
      <RadarCard items={radar} domains={domains} onOpenMessage={onOpenMessage} compact={compact} />
      <HorizonCard items={horizon} baseDate={activeBrief.date} domains={domains} onOpenMessage={onOpenMessage} compact={compact} />
      {engineering.length > 0 && <EngineeringSection items={engineering} domains={domains} compact={compact} />}

      {(quietDomains.length > 0 || totalFilteredCount > 0 || scopedFilteredDomains.length > 0) && (
        <section className="overflow-hidden rounded-xl border border-stone-200/80 bg-white">
          {quietDomains.length > 0 && (
            <div className="flex flex-wrap items-center gap-2 border-b border-stone-100 bg-stone-50/50 px-4 py-2.5 text-xs text-stone-500">
              <span className="font-medium text-stone-600">{t.quietDomains}</span>
              {quietDomains.map((sec, idx) => {
                const domId = sec.domain ? domains.resolve(sec.domain) ?? sec.domain : domains.resolve(sec.label);
                return (
                  <Tooltip key={`${sec.label}-${idx}`} content={sec.summary}>
                    <span className="inline-flex items-center gap-1.5 rounded-full border border-stone-200/80 bg-white px-2.5 py-0.5 text-xs leading-4 text-stone-600">
                      <SectionDot domain={domId} /><span>{domains.shortOf(domId ?? "") || sec.label}</span><span className="text-stone-400">{t.cleared}</span>
                    </span>
                  </Tooltip>
                );
              })}
            </div>
          )}

          {(totalFilteredCount > 0 || scopedFilteredDomains.length > 0) && (
            <div>
              <button type="button" onClick={() => setNoiseOpen((v) => !v)} className="flex w-full items-center gap-2 px-4 py-2.5 text-left text-xs text-stone-500 transition hover:bg-stone-50 hover:text-stone-700">
                <ChevronRight className={`h-3.5 w-3.5 shrink-0 transition-transform duration-200 ${noiseOpen ? "rotate-90" : ""}`} />
                <Filter className="h-3 w-3 shrink-0 text-stone-400" />
                <span className="font-medium text-stone-600">{t.noiseFiltered(totalFilteredCount, domainScope === "all" && structured.stats?.noise_ratio ? structured.stats.noise_ratio : "")}</span>
                {!noiseOpen && topFilteredPreview && <span className="min-w-0 flex-1 truncate text-xs text-stone-400">· {topFilteredPreview}</span>}
              </button>
              <Collapsible open={noiseOpen} mountOnFirstOpen>
                <div className="divide-y divide-stone-100 border-t border-stone-100">
                  {scopedFilteredDomains.map((sec, sIdx) => {
                    const domId = sec.domain ? domains.resolve(sec.domain) ?? sec.domain : domains.resolve(sec.label);
                    const filt = sec.filtered!;
                    return (
                      <div key={`${sec.label}-${sIdx}`} className="space-y-1.5 px-4 py-3">
                        <div className="flex items-center gap-2 text-xs font-semibold text-stone-700"><SectionDot domain={domId} /><span>{sec.label}</span><span className="font-mono text-xs font-normal text-stone-400">{t.count(filt.count)}</span></div>
                        {filt.groups.length > 0 ? (
                          <div className="space-y-1 pl-4">
                            {filt.groups.map((g, gi) => (
                              <div key={gi} className="flex flex-wrap items-start justify-between gap-2 text-xs leading-relaxed">
                                <div className="min-w-0 flex-1">
                                  <span className="font-medium text-stone-700">{g.chat}</span>
                                  {g.count > 0 && <span className="ml-1.5 rounded bg-stone-100 px-1.5 py-0.5 font-mono text-xs leading-4 text-stone-600">{t.count(g.count)}</span>}
                                  {g.time_range && <span className="ml-1.5 font-mono text-xs text-stone-400">{g.time_range}</span>}
                                  {g.reason && <span className="ml-1.5 text-stone-500">— {g.reason}</span>}
                                </div>
                                {domId && g.source_ids.length > 0 && <SourceContextChip domain={domId} id={g.source_ids[0]} onOpenMessage={onOpenMessage} />}
                              </div>
                            ))}
                          </div>
                        ) : <p className="pl-4 text-xs text-stone-500">{filt.summary}</p>}
                      </div>
                    );
                  })}
                </div>
              </Collapsible>
            </div>
          )}
        </section>
      )}

      {!compact && aiReady.length > 0 && (
        <section className="space-y-2.5 rounded-xl border border-indigo-200/70 bg-indigo-50/35 p-4">
          <div className="flex items-center gap-2"><Sparkles className="h-3.5 w-3.5 text-indigo-600" /><h2 className="text-xs font-semibold uppercase tracking-wide text-indigo-950">{t.aiReady}</h2></div>
          <div className="space-y-2">
            {aiReady.map((a, idx) => {
              const dInfo = domainBadgeInfo(domains, a.domain);
              return (
                <div key={idx} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-indigo-100/90 bg-white/85 px-3 py-2">
                  <div className="min-w-0 flex-1 space-y-0.5 text-xs leading-relaxed text-stone-700">
                    <div className="flex flex-wrap items-center gap-1.5">{a.domain && <Badge color={dInfo.color ?? undefined}>{dInfo.label}</Badge>}{a.title && <span className="font-semibold text-stone-900">{a.title}</span>}</div>
                    {a.detail && <p className="break-words text-stone-600">{renderInlineRich(a.detail)}</p>}
                  </div>
                  {onAskZeno && (
                    <Button variant="secondary" size="xs" onClick={() => onAskZeno({ domain: dInfo.id ?? domainScope, title: a.title || a.detail.slice(0, 24), initialPrompt: t.aiReadyPrompt(a.title, a.detail) })}>
                      {t.letZeno}<ArrowRight className="h-3 w-3" />
                    </Button>
                  )}
                </div>
              );
            })}
          </div>
        </section>
      )}
    </div>
  );

  if (compact) {
    if (!brief.raw) return emptyState;
    return (
      <div className="space-y-4">
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0 space-y-1">
            <h3 className="text-base font-semibold tracking-tight text-stone-900">{structured.title || t.defaultTitle(t.kinds.daily, brief.date || t.latest)}</h3>
            {structured.generated_at && <p className="font-mono text-xs text-stone-400">{structured.generated_at}</p>}
          </div>
          <Button variant="secondary" size="sm" onClick={() => setShowRaw((v) => !v)}>{showRaw ? <FileText className="h-3.5 w-3.5" /> : <Code2 className="h-3.5 w-3.5" />}{showRaw ? t.intelView : t.markdown}</Button>
        </div>
        {showRaw ? <pre className="overflow-x-auto whitespace-pre-wrap rounded-xl bg-stone-950 p-4 font-mono text-xs leading-relaxed text-stone-200">{brief.raw}</pre> : intelligenceBody}
      </div>
    );
  }

  return (
    <div className="h-full min-h-0 flex-1 overflow-y-auto bg-[#fafaf8]">
      <div className="mx-auto max-w-4xl px-6 py-7 sm:px-10 sm:py-8">
        {!activeBrief.raw && !archiveOptions.length ? emptyState : (
          <div className={isWeeklyProse ? "space-y-6" : "space-y-5"}>
            <BriefHeader
              kindLabel={kindLabel} activeBrief={activeBrief} structured={structured} brief={brief}
              archiveOptions={archiveOptions} selectedFile={selectedFile} loadingFile={loadingFile}
              showRaw={showRaw} copiedRaw={copyRaw.copied} livePendingTriage={livePendingTriage}
              onSelectFile={handleSelectFile} onToggleRaw={() => setShowRaw((v) => !v)} onCopyRaw={() => copyRaw.copy(activeBrief.raw)}
            />
            {isWeeklyProse ? <div className="rounded-xl border border-stone-200/90 bg-white p-6"><MarkdownBody markdown={activeBrief.raw} /></div>
              : !activeBrief.raw ? emptyState
              : showRaw ? <pre className="overflow-x-auto whitespace-pre-wrap rounded-xl bg-stone-950 p-5 font-mono text-xs leading-relaxed text-stone-200">{activeBrief.raw}</pre>
              : intelligenceBody}
          </div>
        )}
      </div>
    </div>
  );
}

// ---------------- Sub-components ----------------

function BriefSectionCard({ icon, title, count, countTone = "neutral", extraLeft, right, children }: {
  icon: ReactNode; title: string; count: number; countTone?: BadgeTone; extraLeft?: ReactNode; right?: ReactNode; children: ReactNode;
}) {
  return (
    <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-stone-100 bg-stone-50/70 px-4 py-2.5">
        <div className="flex items-center gap-2">{icon}<h2 className="text-sm font-semibold text-stone-900">{title}</h2><Badge tone={countTone}>{count}</Badge>{extraLeft}</div>
        {right}
      </div>
      {children}
    </section>
  );
}

function BriefHeader({ kindLabel, activeBrief, structured, brief, archiveOptions, selectedFile, loadingFile, showRaw, copiedRaw, livePendingTriage, onSelectFile, onToggleRaw, onCopyRaw }: {
  kindLabel: string; activeBrief: BriefData; structured: BriefStructured; brief: BriefData;
  archiveOptions: Array<{ value: string; label: string }>; selectedFile: string; loadingFile: boolean;
  showRaw: boolean; copiedRaw: boolean; livePendingTriage: { total: number; pending: number; high: number };
  onSelectFile: (v: string) => Promise<void>; onToggleRaw: () => void; onCopyRaw: () => void;
}) {
  const tt = useT(), t = tt.brief;
  const dailyN = brief.history?.length ?? 0;
  const weeklyN = brief.weekly_history?.length ?? 0;
  return (
    <header className="flex flex-wrap items-start justify-between gap-4 border-b border-stone-200/80 pb-4">
      <div className="min-w-0 flex-1 space-y-1.5">
        <div className="flex flex-wrap items-center gap-2 text-xs font-medium text-stone-400">
          <span>{kindLabel}</span>
          {activeBrief.date && <><span>·</span><span className="font-mono">{activeBrief.date}</span></>}
          {structured.generated_at && <><span>·</span><span className="font-mono">{structured.generated_at}</span></>}
          {dailyN + weeklyN > 1 && <><span>·</span><span>{t.archiveCounts(dailyN, weeklyN)}</span></>}
          {livePendingTriage.total > 0 && livePendingTriage.pending === 0 && <Badge tone="success"><CheckCircle2 className="h-3 w-3" />{t.allCleared}</Badge>}
        </div>
        <h1 className="text-xl font-semibold tracking-tight text-stone-900">{structured.title || t.defaultTitle(kindLabel, activeBrief.date || t.latest)}</h1>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        {(archiveOptions.length > 1 || weeklyN > 0) && <Select value={selectedFile || brief.filename || archiveOptions[0]?.value || ""} onValueChange={(v) => void onSelectFile(v)} options={archiveOptions} disabled={loadingFile} triggerClassName="w-44" />}
        {showRaw && activeBrief.raw && <Button variant="ghost" size="sm" onClick={onCopyRaw}><CopyIcon copied={copiedRaw} className="h-3.5 w-3.5" />{copiedRaw ? tt.ask.copied : tt.ask.copy}</Button>}
        {activeBrief.raw && <Button variant="secondary" size="sm" onClick={onToggleRaw}>{showRaw ? <FileText className="h-3.5 w-3.5" /> : <Code2 className="h-3.5 w-3.5" />}{showRaw ? t.intelView : t.markdownRaw}</Button>}
      </div>
    </header>
  );
}

// Keys are the outcome values the brief writer emits (zh-CN), so they stay untranslated.
const OUTCOME_TONE: Record<string, BadgeTone> = { 他人已闭环: "success", 已闭环: "success", 已完成: "success", 团队处理: "indigo", 协作进展: "violet" }; // i18n-ignore: matches backend brief outcome values
function FyiSection({ items, domains, onOpenMessage }: { items: BriefFyiItem[]; domains: DomainRegistry; onOpenMessage: OpenMessageFn }) {
  const t = useT().brief;
  return (
    <BriefSectionCard icon={<Users className="h-3.5 w-3.5 text-emerald-600" />} title={t.fyiTitle} count={items.length} right={<span className="text-xs text-stone-400">{t.fyiHint}</span>}>
      <div className="divide-y divide-stone-100">
        {items.map((item, idx) => {
          const dInfo = domainBadgeInfo(domains, item.domain);
          return (
            <div key={idx} className="space-y-1 px-4 py-3">
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
                  <Badge color={dInfo.color ?? undefined}>{dInfo.label}</Badge>
                  {item.outcome && <Badge tone={OUTCOME_TONE[item.outcome] ?? "neutral"}>{item.outcome}</Badge>}
                  <span className="text-sm font-medium text-stone-900 break-words">{item.topic}</span>
                </div>
                {item.time && <span className="shrink-0 font-mono text-xs text-stone-400">{item.time}</span>}
              </div>
              {item.summary && item.summary !== item.topic && <p className="text-xs leading-relaxed text-stone-600 break-words">{item.summary}</p>}
              {(item.owner || item.chat || (dInfo.id && item.source_ids.length > 0)) && (
                <div className="flex flex-wrap items-center gap-1.5 pt-0.5 text-xs text-stone-400">
                  {item.owner && <span className="rounded bg-stone-100 px-1.5 py-0.5 text-stone-600">{t.owner(item.owner)}</span>}
                  {item.chat && <span className="rounded bg-stone-100 px-1.5 py-0.5 text-stone-500">{item.chat}</span>}
                  {dInfo.id && item.source_ids.slice(0, 2).map((id, si) => <SourceContextChip key={id} domain={dInfo.id!} id={id} label={item.source_ids.length > 1 ? t.sourceN(si + 1) : t.source} onOpenMessage={onOpenMessage} />)}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </BriefSectionCard>
  );
}

const RADAR_KIND_TONE: Record<string, BadgeTone> = { waiting_other: "indigo", overdue: "danger", system: "warn", stalled: "warn" };
function RadarCard({ items, domains, onOpenMessage, compact = false }: { items: BriefRadarItem[]; domains: DomainRegistry; onOpenMessage: OpenMessageFn; compact?: boolean }) {
  const t = useT().brief;
  const useGrid = !compact && items.length >= 2;
  return (
    <BriefSectionCard icon={<Radar className="h-3.5 w-3.5 text-amber-600" />} title={t.radarTitle} count={items.length} countTone={items.length > 0 ? "warn" : "neutral"} right={<span className="text-xs text-stone-400">{t.radarHint}</span>}>
      {!items.length ? <div className="px-4 py-4 text-center text-xs text-stone-400">{t.radarEmpty}</div> : (
        <div className={useGrid ? "grid grid-cols-1 gap-2.5 p-3 md:grid-cols-2" : "divide-y divide-stone-100"}>
          {items.map((r, idx) => {
            const dInfo = domainBadgeInfo(domains, r.domain);
            const kind = r.kind in RADAR_KIND_TONE ? r.kind : "stalled";
            const kMeta = { label: t.radarKinds[kind], tone: RADAR_KIND_TONE[kind] };
            const cls = useGrid ? `flex flex-col gap-1.5 rounded-lg border px-3.5 py-2.5 ${r.kind === "overdue" ? "border-rose-200/80 bg-rose-50/25" : "border-stone-200/80 bg-stone-50/35"}` : "space-y-1 px-4 py-3";
            return (
              <div key={idx} className={cls}>
                <div className="flex items-center justify-between gap-2">
                  <div className="flex flex-wrap items-center gap-1.5"><Badge color={dInfo.color ?? undefined}>{dInfo.label}</Badge><Badge tone={kMeta.tone}>{r.badge || kMeta.label}</Badge></div>
                  {dInfo.id && r.source_ids.length > 0 && <SourceContextChip domain={dInfo.id} id={r.source_ids[0]} onOpenMessage={onOpenMessage} />}
                </div>
                <div className="text-sm font-medium leading-snug text-stone-900 break-words">{r.title}</div>
                {r.detail && <p className="text-xs leading-relaxed text-stone-600 break-words">{r.detail}</p>}
              </div>
            );
          })}
        </div>
      )}
    </BriefSectionCard>
  );
}

const formatShortDate = (d: string) => (d.length >= 10 ? d.slice(5, 10) : d);
const parseUtcDay = (s: string) => { const m = s.match(/^(\d{4})-(\d{2})-(\d{2})$/); return m ? Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3])) : null; };
const weekdayLabel = (d: string) => { const ms = parseUtcDay(d); return ms !== null ? tr().brief.weekdays[new Date(ms).getUTCDay()] ?? "" : ""; };
const horizonCardToneCls = (tone?: BadgeTone) =>
  tone === "danger" ? "border-rose-200/85 bg-rose-50/35 hover:border-rose-300"
    : tone === "warn" ? "border-amber-200/85 bg-amber-50/35 hover:border-amber-300"
    : tone === "indigo" ? "border-indigo-200/80 bg-indigo-50/30 hover:border-indigo-300"
    : "border-stone-200/80 bg-stone-50/35 hover:border-stone-300/90 hover:bg-white";

function relativeDayLabel(targetDate: string, baseDate?: string): { text: string; tone: BadgeTone } | null {
  const tMs = parseUtcDay(targetDate);
  const bMs = parseUtcDay(baseDate && /^\d{4}-\d{2}-\d{2}$/.test(baseDate) ? baseDate : new Date().toISOString().slice(0, 10));
  if (tMs === null || bMs === null) return null;
  const diff = Math.round((tMs - bMs) / 86_400_000), t = tr().brief;
  if (diff < 0) return { text: t.overdue, tone: "danger" };
  if (diff === 0) return { text: t.sameDay, tone: "warn" };
  if (diff === 1) return { text: t.nextDay, tone: "indigo" };
  return { text: diff === 2 ? t.dayAfter : t.daysLater(diff), tone: "neutral" };
}

function HorizonItemBody({ h, dInfo, onOpenMessage, clamp }: { h: BriefHorizonItem; dInfo: ReturnType<typeof domainBadgeInfo>; onOpenMessage: OpenMessageFn; clamp?: boolean }) {
  return (
    <>
      <div className={`${clamp ? "" : "mt-2 "}flex items-center justify-between gap-1.5`}>
        <Badge color={dInfo.color ?? undefined}>{dInfo.label}</Badge>
        {dInfo.id && h.source_ids.length > 0 && <SourceContextChip domain={dInfo.id} id={h.source_ids[0]} onOpenMessage={onOpenMessage} />}
      </div>
      <div className={`${clamp ? "mt-2 line-clamp-3" : "mt-1.5"} text-sm font-medium leading-snug text-stone-900 break-words`} title={clamp ? h.title : undefined}>{h.title}</div>
      {h.note && <p className={`mt-1 ${clamp ? "line-clamp-2 " : ""}text-xs leading-relaxed text-stone-500 break-words`} title={clamp ? h.note : undefined}>{h.note}</p>}
    </>
  );
}

function HorizonCard({ items, baseDate, domains, onOpenMessage, compact = false }: { items: BriefHorizonItem[]; baseDate?: string; domains: DomainRegistry; onOpenMessage: OpenMessageFn; compact?: boolean }) {
  const t = useT().brief;
  const scrollRef = useRef<HTMLDivElement>(null);
  const [expanded, setExpanded] = useState(false);
  const [scrollState, setScrollState] = useState({ left: false, right: false });
  const isExpanded = expanded && items.length > 2;

  const updateScrollState = useCallback(() => {
    const el = scrollRef.current;
    if (!el) { setScrollState({ left: false, right: false }); return; }
    const [left, right] = [el.scrollLeft > 1, el.scrollLeft + el.clientWidth < el.scrollWidth - 1];
    setScrollState((prev) => (prev.left === left && prev.right === right ? prev : { left, right }));
  }, []);

  useEffect(() => {
    if (isExpanded) { setScrollState({ left: false, right: false }); return; }
    const el = scrollRef.current;
    if (!el) return;
    updateScrollState();
    const ro = new ResizeObserver(updateScrollState);
    ro.observe(el);
    if (el.firstElementChild) ro.observe(el.firstElementChild);
    return () => ro.disconnect();
  }, [items, isExpanded, compact, updateScrollState]);

  useEffect(() => { if (scrollRef.current) { scrollRef.current.scrollLeft = 0; updateScrollState(); } }, [baseDate, updateScrollState]);
  const scrollByStep = (dir: -1 | 1) => { const el = scrollRef.current; if (el) el.scrollBy({ left: dir * Math.max(244, Math.floor(el.clientWidth * 0.72)), behavior: "smooth" }); };

  const [firstMd, lastMd] = [items.length ? formatShortDate(items[0].date) : "", items.length > 1 ? formatShortDate(items[items.length - 1].date) : ""];
  const dateRange = firstMd && lastMd && firstMd !== lastMd ? `${firstMd} — ${lastMd}` : "";
  const isScrollable = scrollState.left || scrollState.right;

  return (
    <BriefSectionCard
      icon={<CalendarClock className="h-3.5 w-3.5 text-indigo-600" />} title={t.horizonTitle} count={items.length}
      extraLeft={dateRange ? <span className="hidden font-mono text-xs text-stone-400 sm:inline">{dateRange}</span> : undefined}
      right={
        <div className="flex items-center gap-2">
          <span className="hidden text-xs text-stone-400 sm:inline">{t.horizonHint}</span>
          {!isExpanded && isScrollable && (
            <div className="flex items-center gap-0.5">
              <Button variant="ghost" size="icon-xs" disabled={!scrollState.left} onClick={() => scrollByStep(-1)} aria-label={t.scrollLeft}><ChevronLeft className="h-3.5 w-3.5" /></Button>
              <Button variant="ghost" size="icon-xs" disabled={!scrollState.right} onClick={() => scrollByStep(1)} aria-label={t.scrollRight}><ChevronRight className="h-3.5 w-3.5" /></Button>
            </div>
          )}
          {(isExpanded || isScrollable) && <Button variant="ghost" size="xs" onClick={() => setExpanded((v) => !v)}>{isExpanded ? t.timelineView : t.expandAll}</Button>}
        </div>
      }
    >
      {!items.length ? <div className="px-4 py-4 text-center text-xs text-stone-400">{t.horizonEmpty}</div> : isExpanded ? (
        <div className={compact ? "grid grid-cols-1 gap-2.5 p-3 sm:grid-cols-2" : "grid grid-cols-1 gap-2.5 p-3 sm:grid-cols-2 lg:grid-cols-3"}>
          {items.map((h, idx) => {
            const dInfo = domainBadgeInfo(domains, h.domain);
            const rel = relativeDayLabel(h.date, baseDate);
            const wk = weekdayLabel(h.date);
            return (
              <div key={idx} className={`flex flex-col rounded-lg border px-3 py-2.5 transition ${horizonCardToneCls(rel?.tone)}`}>
                <div className="flex items-center justify-between gap-2">
                  <div className="flex min-w-0 items-center gap-1.5">
                    <span className="h-2 w-2 shrink-0 rounded-full" style={{ backgroundColor: dInfo.color ?? "#78716c" }} />
                    <span className="font-mono text-xs font-semibold text-stone-800">{formatShortDate(h.date)}</span>
                    {wk && <span className="text-2xs text-stone-400">{wk}</span>}
                    {h.time && <span className="font-mono text-2xs text-stone-500">{h.time}</span>}
                  </div>
                  {rel && <Badge tone={rel.tone}>{rel.text}</Badge>}
                </div>
                <HorizonItemBody h={h} dInfo={dInfo} onOpenMessage={onOpenMessage} />
              </div>
            );
          })}
        </div>
      ) : (
        <div className="relative">
          {scrollState.left && <div aria-hidden="true" className="pointer-events-none absolute bottom-2 left-0 top-0 z-20 w-7 bg-gradient-to-r from-white via-white/80 to-transparent" />}
          {scrollState.right && <div aria-hidden="true" className="pointer-events-none absolute bottom-2 right-0 top-0 z-20 w-10 bg-gradient-to-l from-white via-white/80 to-transparent" />}
          <div ref={scrollRef} onScroll={updateScrollState} className="snap-x snap-proximity scroll-px-4 overflow-x-auto">
            <div className="flex min-w-full w-max items-stretch px-4 pb-3.5 pt-3.5">
              {items.map((h, idx) => {
                const dInfo = domainBadgeInfo(domains, h.domain);
                const rel = relativeDayLabel(h.date, baseDate);
                const wk = weekdayLabel(h.date);
                const isLast = idx === items.length - 1;
                const colW = items.length === 1 ? "w-full max-w-[360px] shrink-0" : !compact && items.length <= 3 ? "min-w-[232px] max-w-[360px] flex-1" : compact ? (isLast ? "w-[216px] shrink-0" : "w-[228px] shrink-0") : isLast ? "w-[232px] shrink-0" : "w-[244px] shrink-0";
                return (
                  <div key={idx} className={`flex snap-start flex-col ${colW}`}>
                    <div className={`flex items-baseline justify-between gap-2 pb-2 ${isLast ? "" : "pr-3"}`}>
                      <div className="flex min-w-0 items-baseline gap-1.5"><span className="font-mono text-xs font-semibold text-stone-800">{formatShortDate(h.date)}</span>{wk && <span className="text-2xs text-stone-400">{wk}</span>}{h.time && <span className="font-mono text-2xs text-stone-500">{h.time}</span>}</div>
                      {rel && <Badge tone={rel.tone}>{rel.text}</Badge>}
                    </div>
                    <div className="relative flex h-4 items-center">
                      <span className="relative z-10 h-2.5 w-2.5 shrink-0 rounded-full ring-[3px] ring-white" style={{ backgroundColor: dInfo.color ?? "#78716c" }} />
                      <span className={isLast ? "h-[1.5px] flex-1 bg-gradient-to-r from-stone-200/80 to-transparent" : "h-[1.5px] flex-1 bg-stone-200/90"} />
                    </div>
                    <div className={`mt-2 flex flex-1 flex-col ${isLast ? "" : "pr-3"}`}>
                      <div className={`flex flex-1 flex-col rounded-lg border px-3 py-2.5 transition ${horizonCardToneCls(rel?.tone)}`}><HorizonItemBody h={h} dInfo={dInfo} onOpenMessage={onOpenMessage} clamp /></div>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      )}
    </BriefSectionCard>
  );
}

function EngineeringSection({ items, domains, compact }: { items: BriefEngineeringItem[]; domains: DomainRegistry; compact: boolean }) {
  const t = useT().brief;
  return (
    <section className="space-y-2.5">
      <div className="flex items-center gap-2 px-0.5"><GitBranch className="h-3.5 w-3.5 text-stone-500" /><h2 className="text-xs font-semibold uppercase tracking-wider text-stone-500">{t.engineering}</h2></div>
      <div className={compact ? "space-y-2.5" : "grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3"}>
        {items.map((eng, idx) => (
          <div key={idx} className="space-y-2 rounded-xl border border-stone-200/85 bg-white p-3.5">
            <div className="flex items-center justify-between gap-2">
              <div className="flex min-w-0 items-center gap-2"><SectionDot domain={domainBadgeInfo(domains, eng.domain, eng.label).id} /><span className="truncate text-xs font-semibold text-stone-900">{eng.label}</span></div>
              <span className={`h-2 w-2 shrink-0 rounded-full ${statusDotCls(eng.status)}`} />
            </div>
            {eng.metrics.length > 0 && <div className="flex flex-wrap items-center gap-1.5">{eng.metrics.map((m, mi) => <MetricChip key={mi} metric={m} />)}</div>}
            {eng.summary && <p className="text-xs leading-relaxed text-stone-600">{eng.summary}</p>}
            {eng.notes.length > 1 && <ul className="space-y-0.5 text-xs text-stone-500">{eng.notes.slice(1).map((n, ni) => <li key={ni}>· {n}</li>)}</ul>}
          </div>
        ))}
      </div>
    </section>
  );
}

const SourcePill = ({ src }: { src: BriefSourceStatus }) => (
  <Tooltip content={src.detail || src.label}>
    <span className="inline-flex items-center gap-1.5 rounded-full border border-stone-200/80 bg-white px-2.5 py-1 text-xs shadow-[0_1px_1px_rgba(0,0,0,0.02)]">
      <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${statusDotCls(src.status)}`} /><span className="font-medium text-stone-700">{src.label}</span>
      {src.delta && <span className="font-mono text-2xs text-stone-500">{src.delta}</span>}
    </span>
  </Tooltip>
);

const MetricChip = ({ metric }: { metric: BriefMetric }) => (
  <span className="inline-flex items-center gap-1 rounded-md border border-stone-200/70 bg-white px-2 py-0.5 text-xs leading-4 text-stone-600">
    <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${statusDotCls(metric.tone, true)}`} />
    {metric.label && <span className="font-medium text-stone-700">{metric.label}</span>}
    {metric.value && <span className="font-mono text-stone-500">{metric.value}</span>}
  </span>
);

function SourceContextChip({ domain, id, label, onOpenMessage }: { domain: DomainId; id: string; label?: string; onOpenMessage: OpenMessageFn }) {
  const t = useT().brief;
  return (
  <Tooltip content={t.viewContext(id)}>
    <button type="button" onClick={(e) => { e.stopPropagation(); onOpenMessage(domain, id); }} className="inline-flex shrink-0 items-center gap-1 rounded-md border border-stone-200/80 bg-stone-50 px-2 py-0.5 text-xs font-medium leading-4 text-stone-600 transition hover:border-stone-300 hover:bg-stone-100 hover:text-stone-900">
      <MessageSquareText className="h-3 w-3 text-stone-400" />{label ?? t.source}
    </button>
  </Tooltip>
  );
}

function SectionDot({ domain }: { domain: DomainId | null }) {
  const domains = useDomains();
  return domain
    ? <span className={`h-2 w-2 shrink-0 rounded-full ${DOM_CLS.dot}`} style={domStyle(domains.colorOf(domain))} />
    : <span className="h-2 w-2 shrink-0 rounded-full bg-stone-400" />;
}
