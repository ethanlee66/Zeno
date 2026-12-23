import type { DomainRegistry } from "../../domains";
import { tr } from "../../i18n";
import type { UsageBreakdownResponse, UsageBreakdownRow } from "../../types";
import { formatModelDisplay } from "../ask/engineDisplay";
import { kindLabel, providerColor, providerName, type UsageMetric } from "./usageFormat";

export type UsageDim = "kind" | "domain" | "model" | "provider";
export type UsageFilters = Partial<Record<UsageDim, string>>;

export interface UsageTotals {
  input: number; output: number; cacheRead: number; cacheWrite: number;
  /** null until a call reports a cost. */
  cost: number | null;
  calls: number; unmetered: number; uncosted: number; sessions: Set<string>;
}
export interface UsageGroup extends UsageTotals { key: string; label: string; color: string; engine: string; provider: string; }
export interface UsageSeries { key: string; name: string; color: string; values: number[]; }
export interface UsageView { totals: UsageTotals; groups: UsageGroup[]; groupsTotal: number; series: UsageSeries[]; }

/** Ledger domain of Ask Zeno chats that are not bound to one workspace. */
const CROSS_DOMAIN = "all";
const SEP = "\u0000";
const OTHER = `${SEP}other`;
const OTHER_COLOR = "var(--chart-other)";
/** Fixed slots, so a purpose keeps its color across ranges and filters. */
const KIND_SLOTS = ["workbench", "chat", "triage", "task_session", "memory_dream", "reply_draft"];
const MODEL_SLOTS = 5;
const slotColor = (slot: number) => (slot < 0 ? OTHER_COLOR : `var(--chart-${slot + 1})`);

const emptyTotals = (): UsageTotals => ({ input: 0, output: 0, cacheRead: 0, cacheWrite: 0, cost: null, calls: 0, unmetered: 0, uncosted: 0, sessions: new Set() });
const rowTokens = (r: UsageBreakdownRow) => r.input_tokens + r.output_tokens + r.cache_read_tokens + r.cache_write_tokens;
export const tokensOf = (t: UsageTotals) => t.input + t.output + t.cacheRead + t.cacheWrite;
export const metricOf = (t: UsageTotals, metric: UsageMetric) => (metric === "tokens" ? tokensOf(t) : t.cost ?? 0);
/** Share of the prompt served from cache; null when nothing was sent. */
export const cacheHitOf = (t: UsageTotals) => {
  const prompt = t.input + t.cacheRead + t.cacheWrite;
  return prompt > 0 ? t.cacheRead / prompt : null;
};

function addRow(t: UsageTotals, r: UsageBreakdownRow) {
  t.input += r.input_tokens; t.output += r.output_tokens; t.cacheRead += r.cache_read_tokens; t.cacheWrite += r.cache_write_tokens;
  if (r.cost_usd === null) t.uncosted += r.calls; else t.cost = (t.cost ?? 0) + r.cost_usd;
  t.calls += r.calls; t.unmetered += r.unmetered_calls;
  for (const s of r.sessions) t.sessions.add(s);
}

/** Older rows carry the engine reference (`local_cli:agy/<model>`) instead of the plain model name. */
const modelName = (raw: string) => formatModelDisplay(raw.replace(/^local_cli:[^/]*\/?/, "")).display;

export function usageKey(dim: UsageDim, r: UsageBreakdownRow, domains: DomainRegistry): string {
  if (dim === "kind") return r.kind;
  if (dim === "provider") return r.provider;
  if (dim === "model") return `${r.provider}${SEP}${modelName(r.model)}`;
  return domains.resolve(r.domain) ?? r.domain;
}

export function usageLabel(dim: UsageDim, key: string, domains: DomainRegistry): string {
  if (dim === "kind") return kindLabel(key);
  if (dim === "provider") return providerName(key);
  if (dim === "model") return key.slice(key.indexOf(SEP) + 1);
  return key === CROSS_DOMAIN && !domains.byId[key] ? tr().usage.crossDomain : domains.labelOf(key);
}

/** Color slots come from the unfiltered response, so filtering never repaints what stays on screen. */
function slotsOf(dim: UsageDim, rows: UsageBreakdownRow[], domains: DomainRegistry): string[] {
  if (dim === "kind") return KIND_SLOTS;
  if (dim === "domain") return domains.ids;
  const sums = new Map<string, number>();
  for (const r of rows) {
    const key = usageKey(dim, r, domains);
    sums.set(key, (sums.get(key) ?? 0) + rowTokens(r));
  }
  const ranked = [...sums].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).map(([key]) => key);
  return dim === "model" ? ranked.slice(0, MODEL_SLOTS) : ranked;
}

function colorOf(dim: UsageDim, key: string, slots: string[], domains: DomainRegistry): string {
  if (dim === "domain") return domains.byId[key]?.color || OTHER_COLOR;
  return dim === "provider" ? providerColor(key) : slotColor(slots.indexOf(key));
}

/**
 * One slice for the whole page. `series` ignores the picked bucket (the chart is where it is picked); `groups` ignores
 * the filter of its own dimension, so the other rows stay there to switch to.
 */
export function buildUsageView(
  { rows, buckets }: UsageBreakdownResponse, dim: UsageDim, filters: UsageFilters, bucket: string | null, metric: UsageMetric, domains: DomainRegistry,
): UsageView {
  const dims = Object.keys(filters) as UsageDim[];
  const bucketIdx = new Map(buckets.map((b, i) => [b, i]));
  const slots = slotsOf(dim, rows, domains);
  const totals = emptyTotals(), groups = new Map<string, UsageGroup>(), series = new Map<string, UsageSeries>(), folded = new Set<string>();

  for (const r of rows) {
    const missed = dims.filter((d) => filters[d] !== undefined && usageKey(d, r, domains) !== filters[d]);
    if (missed.some((d) => d !== dim)) continue;
    const key = usageKey(dim, r, domains), color = colorOf(dim, key, slots, domains), inBucket = bucket === null || r.bucket === bucket;
    if (inBucket) {
      let g = groups.get(key);
      if (!g) groups.set(key, g = { ...emptyTotals(), key, label: usageLabel(dim, key, domains), color, engine: r.engine, provider: r.provider });
      addRow(g, r);
    }
    if (missed.length) continue;
    if (inBucket) addRow(totals, r);
    const i = bucketIdx.get(r.bucket);
    if (i === undefined) continue;
    const fold = color === OTHER_COLOR, sk = fold ? OTHER : key;
    if (fold) folded.add(key);
    let s = series.get(sk);
    if (!s) series.set(sk, s = { key: sk, name: usageLabel(dim, key, domains), color, values: buckets.map(() => 0) });
    s.values[i] += metric === "tokens" ? rowTokens(r) : r.cost_usd ?? 0;
  }

  const other = series.get(OTHER);
  if (other && folded.size > 1) other.name = tr().usage.other;
  const rank = (key: string) => { const i = slots.indexOf(key); return i < 0 ? slots.length : i; };
  const list = [...groups.values()].sort((a, b) => metricOf(b, metric) - metricOf(a, metric) || tokensOf(b) - tokensOf(a) || b.calls - a.calls);
  return {
    totals, groups: list, groupsTotal: list.reduce((sum, g) => sum + metricOf(g, metric), 0),
    series: [...series.values()].sort((a, b) => rank(a.key) - rank(b.key)),
  };
}
