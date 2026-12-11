import { useEffect, useState } from "react";
import { fetchLoopMetrics } from "../api";
import { useT } from "../i18n";
import type { EscalationReason, LoopStats } from "../types";
import { Skeleton } from "./ui";

const pct = (r: number | null) => (r === null ? "—" : `${Math.round(r * 100)}%`);
function fmtDuration(s: number | null): string {
  if (s === null) return "—";
  if (s < 60) return `${Math.round(s)}s`;
  return `${Math.floor(s / 60)}m${Math.round(s % 60)}s`;
}

function Stat({ label, value, sub }: { label: string; value: string; sub?: string }) {
  return (
    <div className="min-w-0 px-3.5 py-2.5">
      <div className="truncate text-xs text-stone-500">{label}</div>
      <div className="mt-0.5 text-sm font-semibold tabular-nums text-stone-900">{value}</div>
      {sub && <div className="truncate text-xs tabular-nums text-stone-400">{sub}</div>}
    </div>
  );
}

/** Coding loop metrics (last 7 days) — hidden entirely when the endpoint is unavailable. */
export function CodingLoopMetricsCard({ days = 7 }: { days?: number }) {
  const tm = useT().verify.metrics;
  const [stats, setStats] = useState<LoopStats | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let cancelled = false;
    fetchLoopMetrics(days).then((r) => { if (!cancelled) setStats(r.total); }).catch(() => { if (!cancelled) setFailed(true); });
    return () => { cancelled = true; };
  }, [days]);

  if (failed) return null;
  const escalations = stats ? (Object.entries(stats.escalations) as [EscalationReason, number][]).filter(([, n]) => n > 0) : [];

  return (
    <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
      <div className="flex items-center gap-2 px-4 pt-3.5 pb-2.5">
        <h3 className="text-sm font-semibold text-stone-900">{tm.title(days)}</h3>
        {stats && stats.verifications > 0 && <span className="text-xs text-stone-400">{tm.summary(stats.verifications, stats.rounds)}</span>}
      </div>
      {!stats ? (
        <div className="px-4 pb-4"><Skeleton className="h-12 w-full" /></div>
      ) : stats.verifications === 0 ? (
        <p className="px-4 pb-3.5 text-xs text-stone-400">{tm.empty(days)}</p>
      ) : (
        <>
          <div className="grid grid-cols-2 divide-y divide-stone-100 border-t border-stone-100 sm:grid-cols-5 sm:divide-x sm:divide-y-0">
            <Stat label={tm.firstPass} value={pct(stats.first_pass.rate)} sub={`${stats.first_pass.passed}/${stats.first_pass.total}`} />
            <Stat label={tm.rework} value={pct(stats.rework.rate)} sub={`${stats.rework.converged}/${stats.rework.total}`} />
            <Stat label={tm.falsePositive} value={pct(stats.false_positive.rate)} sub={tm.fpSub(stats.false_positive.refuted, stats.false_positive.confirmed)} />
            <Stat label={tm.dismissed} value={String(stats.dismissed)} />
            <Stat label={tm.avgDuration} value={fmtDuration(stats.avg_duration_s)} />
          </div>
          {escalations.length > 0 && (
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-t border-stone-100 px-4 py-2 text-xs text-stone-500">
              <span className="font-medium text-stone-600">{tm.escalations}</span>
              {escalations.map(([k, n]) => <span key={k}>{tm.escalation[k] ?? k} <span className="tabular-nums text-stone-800">{n}</span></span>)}
            </div>
          )}
        </>
      )}
    </section>
  );
}
