import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { ChartNoAxesColumn, RefreshCw, X } from "lucide-react";
import { fetchUsageBreakdown } from "../api";
import { isSingleSpace, useDomains } from "../domains";
import { useT } from "../i18n";
import type { UsageBreakdownResponse, UsageRange } from "../types";
import { cn } from "../utils/cn";
import { errMsg } from "../utils/common";
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, SegmentedControl, Skeleton, Tooltip } from "./ui";
import { UsageBarChart } from "./usage/UsageBarChart";
import { UsageGroupTable } from "./usage/UsageGroupTable";
import { buildUsageView, cacheHitOf, tokensOf, usageLabel, type UsageDim, type UsageFilters, type UsageTotals } from "./usage/usageData";
import { bucketLabel, fmtCompact, fmtCompactAxis, fmtCount, fmtPct, fmtUsd, fmtUsdAxis, type UsageMetric } from "./usage/usageFormat";

const RANGES: UsageRange[] = ["24h", "7d", "30d", "90d"];
const METRICS: UsageMetric[] = ["tokens", "cost"];
const DIMS: UsageDim[] = ["kind", "domain", "model", "provider"];

export function UsageDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (open: boolean) => void }) {
  const domains = useDomains();
  const tt = useT(), t = tt.usage;
  const [range, setRange] = useState<UsageRange>("30d");
  const [metricPref, setMetricPref] = useState<UsageMetric>("tokens");
  const [dimPref, setDimPref] = useState<UsageDim>("kind");
  const [filters, setFilters] = useState<UsageFilters>({});
  const [bucket, setBucket] = useState<string | null>(null);
  const [data, setData] = useState<UsageBreakdownResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const seqRef = useRef(0);

  const load = useCallback(async (r: UsageRange) => {
    const seq = ++seqRef.current;
    setLoading(true); setError(null);
    try { const next = await fetchUsageBreakdown(r); if (seq === seqRef.current) setData(next); }
    catch (e) { if (seq === seqRef.current) setError(errMsg(e, String(e))); }
    finally { if (seq === seqRef.current) setLoading(false); }
  }, []);

  useEffect(() => { if (open) void load(range); }, [open, range, load]);

  // The previous range stays on screen, dimmed, while the next one loads; it is dropped if that load fails.
  const stale = data !== null && data.range !== range;
  const current = stale && error ? null : data;

  const hasCost = current?.rows.some((r) => r.cost_usd !== null) ?? false;
  const metric = hasCost ? metricPref : "tokens";
  const manyProviders = new Set(current?.rows.map((r) => r.provider)).size > 1;
  const dims = DIMS.filter((d) => (d !== "domain" || !isSingleSpace(domains.list)) && (d !== "provider" || manyProviders));
  const dim = dims.includes(dimPref) ? dimPref : "kind";
  // Refreshing the hourly view moves its window, so a picked hour can fall out of it.
  const pickedBucket = bucket !== null && current?.buckets.includes(bucket) ? bucket : null;

  const view = useMemo(
    () => (current ? buildUsageView(current, dim, filters, pickedBucket, metric, domains) : null),
    [current, dim, filters, pickedBucket, metric, domains],
  );

  const setFilter = (d: UsageDim, key: string | undefined) => setFilters(({ [d]: _, ...rest }) => (key === undefined ? rest : { ...rest, [d]: key }));
  const clearFilters = () => { setFilters({}); setBucket(null); };
  const chips = [
    ...DIMS.flatMap((d) => { const key = filters[d]; return key === undefined ? [] : [{ id: d as string, label: usageLabel(d, key, domains), clear: () => setFilter(d, undefined) }]; }),
    ...(pickedBucket === null ? [] : [{ id: "bucket", label: bucketLabel(pickedBucket, true), clear: () => setBucket(null) }]),
  ];
  const money = metric === "cost";

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent aria-label={t.aria} className="flex h-[min(88dvh,50rem)] max-w-5xl flex-col">
        <DialogDescription className="sr-only">{t.description}</DialogDescription>

        <div className="flex shrink-0 flex-wrap items-center gap-2 px-4 pt-4 pb-2 sm:px-6">
          <DialogTitle className="mr-auto text-base font-semibold text-stone-900">{t.title}</DialogTitle>
          <SegmentedControl value={range} onChange={(r) => { setRange(r); setBucket(null); }} options={RANGES.map((value) => ({ value, label: t.ranges[value] }))} />
          <div className="flex items-center gap-1">
            <Tooltip content={tt.common.refresh}>
              <Button variant="ghost" size="icon-sm" onClick={() => void load(range)} disabled={loading} aria-label={t.refreshAria}>
                <RefreshCw className={cn("h-4 w-4", loading && "animate-spin")} aria-hidden="true" />
              </Button>
            </Tooltip>
            <Tooltip content={tt.common.close} shortcut="Esc">
              <Button variant="ghost" size="icon-sm" onClick={() => onOpenChange(false)} aria-label={t.closeAria}>
                <X className="h-4 w-4" aria-hidden="true" />
              </Button>
            </Tooltip>
          </div>
        </div>

        <div className={cn("min-h-0 flex-1 overflow-y-auto px-4 pt-2 pb-6 transition-opacity sm:px-6", stale && "opacity-50")} aria-busy={loading}>
          {error && (
            <div role="alert" className="mb-4 flex items-center justify-between gap-3 rounded-lg bg-rose-50 px-3 py-2 text-xs text-rose-700">
              <span className="min-w-0 break-words">{t.loadFailed(error)}</span>
              <Button size="xs" onClick={() => void load(range)}>{tt.shell.retry}</Button>
            </div>
          )}

          {!current && !error && <UsageSkeleton />}
          {current?.rows.length === 0 && <UsageEmpty title={t.emptyTitle} hint={t.emptyHint} />}
          {current && view && current.rows.length > 0 && (
            <>
              <UsageSummary totals={view.totals} money={money} hasCost={hasCost} />

              <div className="mt-6 flex flex-wrap items-center gap-2">
                <SegmentedControl value={dim} onChange={setDimPref} options={dims.map((value) => ({ value, label: t.dims[value] }))} />
                {chips.map((c) => (
                  <Button key={c.id} variant="soft" size="xs" onClick={c.clear} aria-label={t.clearFilter(c.label)} className="max-w-48">
                    <span className="truncate">{c.label}</span>
                    <X className="h-3 w-3 shrink-0 text-stone-400" aria-hidden="true" />
                  </Button>
                ))}
                {hasCost && <SegmentedControl value={metric} onChange={setMetricPref} options={METRICS.map((value) => ({ value, label: t.metrics[value] }))} className="ml-auto" />}
              </div>

              {!view.series.length ? (
                <UsageEmpty title={t.noMatch} action={<Button size="sm" onClick={clearFilters}>{t.clearFilters}</Button>} />
              ) : (
                <UsageBarChart
                  buckets={current.buckets} series={view.series} selected={pickedBucket} onSelect={setBucket}
                  formatValue={money ? fmtUsd : fmtCompact} formatAxis={money ? fmtUsdAxis : fmtCompactAxis} integer={!money}
                />
              )}
              {view.groups.length > 0 && (
                <UsageGroupTable
                  dim={dim} groups={view.groups} total={view.groupsTotal} metric={metric} showCost={hasCost}
                  selected={filters[dim]} onSelect={(key) => setFilter(dim, key)}
                />
              )}
            </>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}

function UsageSummary({ totals, money, hasCost }: { totals: UsageTotals; money: boolean; hasCost: boolean }) {
  const t = useT().usage;
  const tokens = tokensOf(totals), hit = cacheHitOf(totals), cost = totals.cost === null ? "—" : fmtUsd(totals.cost);
  const notes = [
    totals.unmetered > 0 && t.unmeteredCalls(fmtCount(totals.unmetered)),
    hasCost && totals.uncosted > 0 && t.uncostedCalls(fmtCount(totals.uncosted)),
  ].filter(Boolean);
  const stats: Array<{ label: string; value: string; sub?: string }> = [
    ...(money ? [{ label: t.totalTokens, value: fmtCompact(tokens) }] : hasCost ? [{ label: t.cost, value: cost }] : []),
    { label: t.newInput, value: fmtCompact(totals.input) },
    { label: t.cacheRead, value: fmtCompact(totals.cacheRead), sub: hit === null ? undefined : t.hitRate(fmtPct(hit)) },
    ...(totals.cacheWrite > 0 ? [{ label: t.cacheWrite, value: fmtCompact(totals.cacheWrite) }] : []),
    { label: t.output, value: fmtCompact(totals.output) },
    { label: t.calls, value: fmtCount(totals.calls), sub: t.sessions(fmtCount(totals.sessions.size)) },
  ];
  return (
    <div>
      <dl className="flex flex-wrap items-baseline-last gap-x-8 gap-y-4">
        <div className="mr-auto pr-4">
          <dt className="text-xs text-stone-500">{money ? t.cost : t.totalTokens}</dt>
          <dd className="mt-1 text-2xl font-bold tracking-[-0.02em] text-stone-900">{money ? cost : fmtCompact(tokens)}</dd>
        </div>
        {stats.map((s) => (
          <div key={s.label}>
            <dt className="text-xs text-stone-500">{s.label}</dt>
            <dd className="mt-1 flex items-baseline gap-1.5 text-base font-semibold text-stone-900">
              {s.value}
              {s.sub && <span className="text-xs font-normal text-stone-500">{s.sub}</span>}
            </dd>
          </div>
        ))}
      </dl>
      {notes.length > 0 && <p className="mt-2 text-xs text-stone-500">{notes.join(" · ")}</p>}
    </div>
  );
}

const UsageEmpty = ({ title, hint, action }: { title: string; hint?: string; action?: ReactNode }) => (
  <div className="flex flex-col items-center justify-center gap-2 py-24 text-center">
    <ChartNoAxesColumn className="h-7 w-7 text-stone-300" aria-hidden="true" />
    <div className="text-sm font-medium text-stone-700">{title}</div>
    {hint && <div className="max-w-sm text-xs text-stone-500">{hint}</div>}
    {action}
  </div>
);

const UsageSkeleton = () => (
  <div className="space-y-6">
    <div className="flex items-end justify-between gap-8">
      <Skeleton className="h-12 w-32" />
      <Skeleton className="h-10 w-1/2" />
    </div>
    <Skeleton className="h-7 w-48 rounded-lg" />
    <Skeleton className="h-60 w-full rounded-lg" />
    <div className="space-y-3">{[0, 1, 2, 3].map((i) => <Skeleton key={i} className="h-7 w-full" />)}</div>
  </div>
);
