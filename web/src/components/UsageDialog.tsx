import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ChartNoAxesColumn, RefreshCw, X } from "lucide-react";
import { fetchUsageBreakdown } from "../api";
import { useDomains } from "../domains";
import type { UsageBreakdownResponse, UsageBreakdownRow, UsageRange } from "../types";
import { useT } from "../i18n";
import { errMsg } from "../utils/common";
import { ProviderIcon } from "./ask/engineDisplay";
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, SegmentedControl, Select, Skeleton, Tooltip, type SelectOption } from "./ui";
import { UsageAreaChart, type UsageChartSeries } from "./usage/UsageAreaChart";
import { KIND_ORDER, bucketLabel, fmtCompact, fmtCount, fmtPct, fmtUsd, fmtUsdAxis, kindLabel, providerColor, providerName, type UsageMetric } from "./usage/usageFormat";

const RANGES: UsageRange[] = ["24h", "7d", "30d", "90d"];
const METRICS: UsageMetric[] = ["cost", "tokens"];
const ALL = "all";
const GHOST_TRIGGER = "border-transparent bg-transparent px-1.5 text-stone-700 hover:border-transparent hover:bg-stone-200/50 focus:border-transparent";
const TYPE_SEGMENTS = [
  { key: "input", cls: "bg-stone-400" }, { key: "cacheRead", cls: "bg-stone-300" },
  { key: "cacheWrite", cls: "bg-stone-500" }, { key: "output", cls: "bg-stone-700" },
] as const;

type DetailMode = "model" | "day";
interface Totals { input: number; output: number; cacheRead: number; cacheWrite: number; cost: number | null; calls: number; unmetered: number; sessions: Set<string>; }
interface ProviderAgg extends Totals { provider: string; engine: string; perBucket: number[]; }
interface DetailAgg extends Totals { key: string; label: string; provider?: string; engine?: string; }

const emptyTotals = (): Totals => ({ input: 0, output: 0, cacheRead: 0, cacheWrite: 0, cost: null, calls: 0, unmetered: 0, sessions: new Set() });
const tokensOf = (t: Pick<Totals, "input" | "output" | "cacheRead" | "cacheWrite">) => t.input + t.output + t.cacheRead + t.cacheWrite;
const fmtMetric = (m: UsageMetric, tokens: number, cost: number | null) => (m === "tokens" ? fmtCompact(tokens) : cost === null ? "—" : fmtUsd(cost));

function useAnimatedNumber(target: number, durationMs = 280): number {
  const [display, setDisplay] = useState(target);
  const currentRef = useRef(target);
  useEffect(() => {
    const reduce = typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    const from = currentRef.current;
    if (reduce || Math.abs(target - from) < 1e-6) {
      currentRef.current = target;
      setDisplay(target);
      return;
    }
    const start = performance.now();
    let raf = 0;
    const step = (now: number) => {
      const t = Math.min(1, (now - start) / durationMs);
      const eased = 1 - Math.pow(1 - t, 3);
      const next = from + (target - from) * eased;
      currentRef.current = next;
      setDisplay(next);
      if (t < 1) raf = requestAnimationFrame(step);
    };
    raf = requestAnimationFrame(step);
    return () => cancelAnimationFrame(raf);
  }, [target, durationMs]);
  return display;
}

function addRow(t: Totals, r: UsageBreakdownRow) {
  t.input += r.input_tokens; t.output += r.output_tokens; t.cacheRead += r.cache_read_tokens; t.cacheWrite += r.cache_write_tokens;
  if (r.cost_usd !== null && r.cost_usd !== undefined) t.cost = (t.cost ?? 0) + r.cost_usd;
  t.calls += r.calls; t.unmetered += r.unmetered_calls;
  for (const s of r.sessions) t.sessions.add(s);
}

function getOrCreate<K, V>(map: Map<K, V>, key: K, create: () => V): V {
  let v = map.get(key);
  if (!v) { v = create(); map.set(key, v); }
  return v;
}

export function UsageDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (open: boolean) => void }) {
  const domains = useDomains();
  const tt = useT(), t = tt.usage;
  const rangeOptions = useMemo(() => RANGES.map((value) => ({ value, label: t.ranges[value] })), [t]);
  const metricOptions = useMemo(() => METRICS.map((value) => ({ value, label: t.metrics[value] })), [t]);
  const [range, setRange] = useState<UsageRange>("30d");
  const [metric, setMetric] = useState<UsageMetric>("tokens");
  const [detail, setDetail] = useState<DetailMode>("model");
  const [domainFilter, setDomainFilter] = useState(ALL);
  const [kindFilter, setKindFilter] = useState(ALL);
  const [providerFilter, setProviderFilter] = useState(ALL);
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

  const domainOf = useCallback((raw: string) => domains.resolve(raw) ?? raw, [domains]);
  const current = data && data.range === range ? data : null;
  const rows = useMemo(() => current?.rows ?? [], [current]);

  const { domainOptions, kindOptions, providerOptions } = useMemo(() => {
    const domIds = [...domains.ids], kinds = new Set<string>(), provs = new Set<string>();
    for (const r of rows) {
      const id = domainOf(r.domain); if (!domIds.includes(id)) domIds.push(id);
      kinds.add(r.kind); provs.add(r.provider);
    }
    if (domainFilter !== ALL && !domIds.includes(domainFilter)) domIds.push(domainFilter);
    if (kindFilter !== ALL) kinds.add(kindFilter);
    if (providerFilter !== ALL) provs.add(providerFilter);
    const kindList = [...KIND_ORDER.filter((k) => kinds.has(k)), ...[...kinds].filter((k) => !KIND_ORDER.includes(k)).sort()];
    return {
      domainOptions: [{ value: ALL, label: t.allDomains }, ...domIds.map((id) => ({ value: id, label: domains.labelOf(id), dotColor: domains.colorOf(id) }))] as SelectOption[],
      kindOptions: [{ value: ALL, label: t.allKinds }, ...kindList.map((k) => ({ value: k, label: kindLabel(k) }))] as SelectOption[],
      providerOptions: [{ value: ALL, label: t.allProviders }, ...[...provs].sort().map((p) => ({ value: p, label: providerName(p), dotColor: providerColor(p) }))] as SelectOption[],
    };
  }, [domains, rows, domainOf, domainFilter, kindFilter, providerFilter, t]);

  const metricOf = useCallback((t: Totals) => (metric === "tokens" ? tokensOf(t) : (t.cost ?? 0)), [metric]);

  const view = useMemo(() => {
    const buckets = current?.buckets ?? [], bucketIdx = new Map(buckets.map((b, i) => [b, i]));
    const totals = emptyTotals(), providers = new Map<string, ProviderAgg>(), models = new Map<string, DetailAgg>(), days = new Map<string, DetailAgg>();
    for (const r of rows) {
      if ((domainFilter !== ALL && domainOf(r.domain) !== domainFilter) || (kindFilter !== ALL && r.kind !== kindFilter) || (providerFilter !== ALL && r.provider !== providerFilter)) continue;
      addRow(totals, r);
      const p = getOrCreate(providers, r.provider, () => ({ ...emptyTotals(), provider: r.provider, engine: r.engine, perBucket: buckets.map(() => 0) }));
      addRow(p, r);
      const bi = bucketIdx.get(r.bucket);
      if (bi !== undefined) p.perBucket[bi] += metric === "tokens" ? r.input_tokens + r.output_tokens + r.cache_read_tokens + r.cache_write_tokens : (r.cost_usd ?? 0);
      const mk = `${r.provider}\u0000${r.model}`;
      addRow(getOrCreate(models, mk, () => ({ ...emptyTotals(), key: mk, label: r.model || t.defaultModel, provider: r.provider, engine: r.engine })), r);
      addRow(getOrCreate(days, r.bucket, () => ({ ...emptyTotals(), key: r.bucket, label: bucketLabel(r.bucket, true) })), r);
    }
    const byMetric = (a: Totals, b: Totals) => metricOf(b) - metricOf(a) || tokensOf(b) - tokensOf(a);
    const providerList = [...providers.values()].sort(byMetric);
    const series: UsageChartSeries[] = (metric === "cost" ? providerList.filter((p) => p.cost !== null) : providerList)
      .map((p) => ({ key: p.provider, name: providerName(p.provider), color: providerColor(p.provider), values: p.perBucket }));
    return { buckets, totals, providerList, modelList: [...models.values()].sort(byMetric), dayList: [...days.values()].sort((a, b) => b.key.localeCompare(a.key)), series };
  }, [current, rows, domainFilter, kindFilter, providerFilter, domainOf, metric, metricOf, t]);

  const { totals, providerList, series } = view;
  const totalTokens = tokensOf(totals), totalMetric = metricOf(totals), hourly = current?.bucket === "hour", promptTotal = totals.input + totals.cacheRead;
  const animTokens = useAnimatedNumber(totalTokens);
  const animCost = useAnimatedNumber(totals.cost ?? 0);
  const animCacheRead = useAnimatedNumber(totals.cacheRead);
  const animInput = useAnimatedNumber(totals.input);
  const animOutput = useAnimatedNumber(totals.output);
  const animHitRate = useAnimatedNumber(promptTotal > 0 ? totals.cacheRead / promptTotal : 0);
  const filters: Array<[string, (v: string) => void, SelectOption[], string]> = [
    [domainFilter, setDomainFilter, domainOptions, t.filterDomain],
    [kindFilter, setKindFilter, kindOptions, t.filterKind],
    [providerFilter, setProviderFilter, providerOptions, t.filterProvider],
  ];

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
        <DialogContent aria-label={t.aria} className="flex h-[88dvh] w-[calc(100vw-2rem)] max-w-6xl flex-col bg-subtle sm:w-[calc(100vw-3rem)]">
          <DialogDescription className="sr-only">{t.description}</DialogDescription>
          <div className="flex shrink-0 flex-wrap items-center gap-x-2 gap-y-2 border-b border-border-subtle bg-white px-4 py-2.5">
            <div className="flex min-w-0 flex-wrap items-center gap-0.5">
              <DialogTitle className="px-1.5 text-base font-semibold text-stone-900">{t.title}</DialogTitle>
              {filters.map(([val, setVal, opts, aria]) => (
                <Fragment key={aria}><span className="text-sm text-stone-300">/</span><Select value={val} onValueChange={setVal} options={opts} aria-label={aria} triggerClassName={GHOST_TRIGGER} /></Fragment>
              ))}
            </div>
            <div className="flex-1" />
            <div className="flex flex-wrap items-center gap-2">
              <SegmentedControl value={range} onChange={setRange} options={rangeOptions} />
              <SegmentedControl value={metric} onChange={setMetric} options={metricOptions} />
              <Tooltip content={tt.common.refresh}>
                <Button variant="ghost" size="icon-sm" onClick={() => void load(range)} disabled={loading} aria-label={t.refreshAria}><RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} /></Button>
              </Tooltip>
              <Tooltip content={tt.common.close} shortcut="Esc">
                <Button variant="ghost" size="icon-sm" onClick={() => onOpenChange(false)} aria-label={t.closeAria}><X className="h-4 w-4" /></Button>
              </Tooltip>
            </div>
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto">
            <div className="mx-auto max-w-5xl space-y-10 px-5 py-7 sm:px-10">
              {error && <p className="text-xs text-rose-600">{t.loadFailed(error)}</p>}
              {!current ? (error ? null : <UsageSkeleton />) : totals.calls === 0 ? (
                <div className="flex flex-col items-center justify-center gap-2 py-24 text-center">
                  <ChartNoAxesColumn className="h-6 w-6 text-stone-300" />
                  <div className="text-sm font-medium text-stone-600">{t.emptyTitle}</div>
                  <div className="text-xs text-stone-400">{t.emptyHint}</div>
                </div>
              ) : (
                <>
                  <section className="grid gap-8 lg:grid-cols-[18rem_minmax(0,1fr)] lg:gap-10">
                    <div className="min-w-0">
                      <div className="text-2xl font-bold tracking-[-0.02em] text-stone-900 tabular-nums">{fmtMetric(metric, Math.round(animTokens), totals.cost === null ? null : animCost)}</div>
                      <div className="mt-1 text-xs text-stone-400">{t.callsSessions(fmtCount(totals.calls), fmtCount(totals.sessions.size))}</div>
                      {totals.unmetered > 0 && <div className="mt-0.5 text-xs text-stone-400">{t.unmeteredCalls(fmtCount(totals.unmetered))}</div>}
                      {metric === "cost" && totals.cost === null && <div className="mt-0.5 text-xs text-stone-400">{t.noCost}</div>}
                      <ul className="mt-6 space-y-5">
                        {providerList.map((p) => {
                          const value = metricOf(p), share = totalMetric > 0 ? value / totalMetric : 0, muted = providerList.length > 1 && share < 0.05;
                          return (
                            <li key={p.provider} className="min-w-0">
                              <div className="flex min-w-0 items-center gap-2">
                                <span className="h-2 w-2 shrink-0 rounded-full" style={{ background: providerColor(p.provider) }} />
                                <ProviderIcon engine={p.engine} provider={p.provider} size={16} />
                                <span className={`truncate text-sm font-medium ${muted ? "text-stone-500" : "text-stone-800"}`}>{providerName(p.provider)}</span>
                                <span className="shrink-0 text-xs text-stone-400">{t.sessions(fmtCount(p.sessions.size))}</span>
                                <span className={`ml-auto shrink-0 pl-2 text-sm font-semibold tabular-nums ${muted ? "text-stone-400" : "text-stone-900"}`}>{fmtMetric(metric, value, p.cost)}</span>
                              </div>
                              <div className={`mt-1 pl-4 text-xs ${muted ? "text-stone-400" : "text-stone-500"}`}>
                                {metric === "tokens"
                                  ? <>{t.tokenShare(fmtPct(share))}{p.cost !== null && ` · ${fmtUsd(p.cost)}`}</>
                                  : <>{p.cost === null ? t.costUnreported : t.costShare(fmtPct(share))} · {fmtCompact(tokensOf(p))} token</>}
                              </div>
                            </li>
                          );
                        })}
                      </ul>
                    </div>
                    <div className="min-w-0">
                      <h3 className="mb-3 text-sm font-semibold text-stone-900">{metric === "tokens" ? (hourly ? t.chartTitle.tokensHour : t.chartTitle.tokensDay) : (hourly ? t.chartTitle.costHour : t.chartTitle.costDay)}</h3>
                      <UsageAreaChart buckets={view.buckets} series={series} formatValue={metric === "tokens" ? fmtCompact : fmtUsd} formatAxis={metric === "tokens" ? fmtCompact : fmtUsdAxis} integer={metric === "tokens"} />
                    </div>
                  </section>

                  <section>
                    <h3 className="mb-3 text-sm font-semibold text-stone-900">{t.totals}</h3>
                    <div className="grid grid-cols-2 gap-x-6 gap-y-4 sm:grid-cols-3 lg:grid-cols-6">
                      {[[t.totalTokens, fmtCompact(Math.round(animTokens))], [t.cachedInput, fmtCompact(Math.round(animCacheRead))], [t.uncachedInput, fmtCompact(Math.round(animInput))], [t.cacheHit, promptTotal > 0 ? fmtPct(animHitRate) : "—"], [t.output, fmtCompact(Math.round(animOutput))], [t.reportedCost, totals.cost === null ? "—" : fmtUsd(animCost)]].map(([label, val]) => (
                        <div key={label} className="min-w-0"><div className="text-xs text-stone-500">{label}</div><div className="mt-1 truncate text-base font-semibold text-stone-900 tabular-nums">{val}</div></div>
                      ))}
                    </div>
                  </section>

                  <section>
                    <h3 className="mb-3 text-sm font-semibold text-stone-500">{t.byType}</h3>
                    <div className="max-w-xl">
                      <div className="flex h-2 w-full gap-0.5 overflow-hidden rounded-full bg-stone-200/60">
                        {totalTokens > 0 && TYPE_SEGMENTS.filter((s) => totals[s.key] > 0).map((s) => (
                          <div key={s.key} className={`h-full min-w-1 rounded-full transition-[width] duration-300 ease-[cubic-bezier(0.23,1,0.32,1)] motion-reduce:transition-none ${s.cls}`} style={{ width: `${(totals[s.key] / totalTokens) * 100}%` }} />
                        ))}
                      </div>
                      <div className="mt-2.5 flex flex-wrap gap-x-5 gap-y-1 text-xs text-stone-500">
                        {TYPE_SEGMENTS.map((s) => (
                          <span key={s.key} className="inline-flex items-center gap-1.5">
                            <span className={`h-2 w-2 rounded-sm ${s.cls}`} />{t.types[s.key]}<span className="tabular-nums text-stone-400">{fmtCompact(totals[s.key])}</span>
                          </span>
                        ))}
                      </div>
                    </div>
                  </section>

                  <section>
                    <div className="mb-2 flex items-center justify-between gap-3">
                      <h3 className="text-sm font-semibold text-stone-900">{t.details}</h3>
                      <SegmentedControl value={detail} onChange={setDetail} options={[{ value: "model", label: t.model }, { value: "day", label: hourly ? t.hour : t.day }]} />
                    </div>
                    <DetailTable rows={detail === "model" ? view.modelList : view.dayList.filter((d) => d.calls > 0)} mode={detail} hourly={hourly} metricOf={metricOf} totalMetric={totalMetric} costMode={metric === "cost"} />
                  </section>
                </>
              )}
            </div>
          </div>
        </DialogContent>
    </Dialog>
  );
}

function DetailTable({ rows, mode, hourly, metricOf, totalMetric, costMode }: {
  rows: DetailAgg[]; mode: DetailMode; hourly: boolean; metricOf: (t: Totals) => number; totalMetric: number; costMode: boolean;
}) {
  const t = useT().usage;
  if (!rows.length) return <p className="py-6 text-center text-xs text-stone-400">{t.noDetails}</p>;
  const topValue = Math.max(...rows.map(metricOf), 0);
  return (
    <table className="w-full table-fixed border-collapse">
      <thead>
        <tr className="border-b border-stone-200 text-xs text-stone-500">
          <th className="w-10 py-2 pl-3 text-left font-normal">#</th>
          <th className="py-2 text-left font-normal">{mode === "model" ? t.model : hourly ? t.time : t.date}</th>
          <th className="w-28 py-2 text-right font-normal">{t.cost}</th>
          <th className="w-20 py-2 text-right font-normal">{t.share}</th>
          <th className="w-24 py-2 pr-3 text-right font-normal">token</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((r, i) => {
          const value = metricOf(r), share = totalMetric > 0 ? value / totalMetric : 0, strong = i === 0 || share >= 0.2;
          return (
            <tr key={r.key} className="border-b border-stone-200/70 transition-colors hover:bg-stone-200/35 last:border-b-0">
              <td className="py-3 pl-3 align-top text-xs text-stone-400 tabular-nums">{i + 1}</td>
              <td className="min-w-0 py-3 pr-4">
                <div className="flex min-w-0 items-center gap-2">
                  {r.provider !== undefined && r.engine !== undefined && <ProviderIcon engine={r.engine} provider={r.provider} size={15} />}
                  <span className={`truncate text-sm ${strong ? "text-stone-900" : "text-stone-500"}`} title={r.label}>{r.label}</span>
                </div>
                <div className="mt-1.5 max-w-xs"><div className="h-0.5 rounded-full transition-[width] duration-300 ease-[cubic-bezier(0.23,1,0.32,1)] motion-reduce:transition-none" style={{ width: `${topValue > 0 ? Math.max(3, (value / topValue) * 100) : 3}%`, background: r.provider !== undefined ? providerColor(r.provider) : "var(--ink-subtle)" }} /></div>
              </td>
              <td className={`py-3 text-right align-top text-sm tabular-nums ${strong ? "text-stone-900" : "text-stone-400"}`}>{r.cost === null ? "—" : fmtUsd(r.cost)}</td>
              <td className={`py-3 text-right align-top text-sm tabular-nums ${strong ? "text-stone-700" : "text-stone-400"}`}>{costMode && r.cost === null ? "—" : fmtPct(share)}</td>
              <td className={`py-3 pr-3 text-right align-top text-sm tabular-nums ${strong ? "text-stone-700" : "text-stone-400"}`}>{fmtCompact(tokensOf(r))}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

const UsageSkeleton = () => (
  <div className="space-y-10">
    <div className="grid gap-8 lg:grid-cols-[18rem_minmax(0,1fr)] lg:gap-10">
      <div className="space-y-3">
        <Skeleton className="h-7 w-28" /><Skeleton className="h-3 w-40" />
        <div className="space-y-5 pt-4">{[0, 1, 2].map((i) => <div key={i} className="space-y-1.5"><Skeleton className="h-4 w-full" /><Skeleton className="h-3 w-2/3" /></div>)}</div>
      </div>
      <div className="space-y-3"><Skeleton className="h-4 w-36" /><Skeleton className="h-64 w-full rounded-xl" /></div>
    </div>
    <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-6">
      {[0, 1, 2, 3, 4, 5].map((i) => <div key={i} className="space-y-1.5"><Skeleton className="h-3 w-16" /><Skeleton className="h-5 w-20" /></div>)}
    </div>
    <Skeleton className="h-40 w-full rounded-xl" />
  </div>
);
