import { useCallback, useEffect, useMemo, useState } from "react";
import { Info, RefreshCw, ShieldAlert } from "lucide-react";
import { fetchNextInputStats } from "../../api";
import { useDomains } from "../../domains";
import { fetchMemoryConfig, fetchMemoryEval, saveMemoryConfig } from "../../memoryApi";
import { useT } from "../../i18n";
import {
  type DreamMode, type EvalDelta, type EvalMetrics, type EvalVariantReport, type MemoryEvalResponse,
} from "../../memoryTypes";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { Badge, Button, Select, Skeleton, Tooltip } from "../ui";

const ALL = "all";
const CREATORS = ["chat", "dream", "checkup", "habits"];
const pct = (x: number) => `${Math.round(x * 100)}%`;
const when = (iso: string) => iso.slice(0, 16).replace("T", " ");

/** Signed delta vs `none`; `good` says which direction is an improvement. */
function DeltaText({ value, pp, good }: { value: number | undefined; pp?: boolean; good: "up" | "down" }) {
  if (value === undefined || value === 0) return null;
  const better = good === "up" ? value > 0 : value < 0;
  const text = pp ? `${value > 0 ? "+" : ""}${Math.round(value * 100)}pp` : `${value > 0 ? "+" : ""}${Number(value.toFixed(2))}`;
  return <span className={`ml-1 text-2xs ${better ? "text-emerald-600" : "text-rose-600"}`}>{text}</span>;
}

function VariantRow({ v, m, d }: { v: EvalVariantReport; m: EvalMetrics | undefined; d: EvalDelta | undefined }) {
  const tm = useT().memory;
  const te = tm.eval;
  const label = tm.labels.evalVariant[v.variant] ?? v.variant;
  if (v.skipped || !m) {
    return (
      <tr className="border-t border-stone-100">
        <td className="py-1.5 pr-3 font-medium text-stone-700">{label}</td>
        <td colSpan={7} className="py-1.5 text-stone-400">{v.skipped === "no_pending_ops" ? te.skippedNoOps : v.skipped ? te.skipped(v.skipped) : te.noSamples}</td>
      </tr>
    );
  }
  return (
    <tr className="border-t border-stone-100 text-stone-600">
      <td className="py-1.5 pr-3 font-medium text-stone-700">{label}</td>
      <td className="py-1.5 pr-3">{m.samples}{m.failed > 0 && <span className="text-rose-600">{te.failedN(m.failed)}</span>}</td>
      <td className="py-1.5 pr-3">{m.reproposals}/{m.rejected_total}<DeltaText value={d?.reproposals} good="down" /></td>
      <td className="py-1.5 pr-3">{te.ratio(m.explicit_hit, m.explicit_total, pct(m.recall_explicit))}<DeltaText value={d?.recall_explicit} pp good="up" /></td>
      <td className="py-1.5 pr-3">{te.ratio(m.implicit_hit, m.implicit_total, pct(m.recall_implicit))}<DeltaText value={d?.recall_implicit} pp good="up" /></td>
      <td className="py-1.5 pr-3">{m.triage_adds_per_sample.toFixed(2)}<DeltaText value={d?.triage_adds_per_sample} good="down" /></td>
      <td className="py-1.5 pr-3">{pct(m.invalid_json_rate)}<DeltaText value={d?.invalid_json_rate} pp good="down" /></td>
      <td className="py-1.5">{Math.round(m.memory_chars_avg)}</td>
    </tr>
  );
}

/** Memory evaluation: the latest offline replay (variant comparison vs no memory) and weekly online metrics (ids / counts only). */
export function MemoryEvalCard({ onToast }: { onToast: ToastFn }) {
  const domains = useDomains();
  const tm = useT().memory;
  const te = tm.eval;
  const refreshLabel = useT().common.refresh;
  const [data, setData] = useState<MemoryEvalResponse | null>(null);
  const [nextStats, setNextStats] = useState<Awaited<ReturnType<typeof fetchNextInputStats>>["domains"]>({});
  const [mode, setMode] = useState<DreamMode | null>(null);
  const [loading, setLoading] = useState(true);
  const [switching, setSwitching] = useState(false);
  const [domain, setDomain] = useState(ALL);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      // The hit rate is an extra: its failure must not hide the evaluation.
      const [res, cfg, next] = await Promise.all([fetchMemoryEval(), fetchMemoryConfig(), fetchNextInputStats().catch(() => null)]);
      setData(res); setNextStats(next?.domains ?? {}); setMode(cfg.config.dreaming.mode);
    } catch (err) { onToast(errMsg(err, te.loadFailed), { tone: "error" }); }
    finally { setLoading(false); }
  }, [onToast, te]);

  useEffect(() => { void load(); }, [load]);

  async function switchToShadow() {
    setSwitching(true);
    try { const res = await saveMemoryConfig({ dreaming: { mode: "shadow" } }); setMode(res.config.dreaming.mode); onToast(te.toShadowDone); }
    catch (err) { onToast(errMsg(err, te.toShadowFailed), { tone: "error" }); }
    finally { setSwitching(false); }
  }

  const report = data?.report ?? null;
  const pick = useCallback((v: EvalVariantReport) => (domain === ALL ? v.overall : v.domains[domain]), [domain]);
  const pickDelta = (v: EvalVariantReport) => (domain === ALL ? v.delta_vs_none : v.domain_deltas?.[domain]);
  const reportDomains = useMemo(() => [...new Set((report?.variants ?? []).flatMap((v) => Object.keys(v.domains)))].sort(), [report]);
  const degraded = useMemo(() => {
    const cur = report?.variants.find((v) => v.variant === "current" && !v.skipped);
    const dr = report?.variants.find((v) => v.variant === "dreamed" && !v.skipped);
    const [c, d] = [cur && pick(cur), dr && pick(dr)];
    return !!c && !!d && d.samples > 0 && (d.recall_explicit < c.recall_explicit - 0.05 || d.reproposals > c.reproposals);
  }, [report, pick]);
  const online = data?.online;
  const answered = Object.entries(nextStats).filter(([, s]) => s.answered > 0);

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 text-xs text-stone-500">
          <span>{te.intro}</span>
          <Tooltip content={te.cliTip}>
            <span tabIndex={0} role="note" className="inline-flex text-stone-400 hover:text-stone-600"><Info className="h-3.5 w-3.5" aria-hidden /></span>
          </Tooltip>
        </div>
        <Button variant="ghost" size="sm" onClick={() => void load()} loading={loading}><RefreshCw className="h-3.5 w-3.5" />{refreshLabel}</Button>
      </div>

      {loading && !data ? <Skeleton className="h-28 w-full rounded-lg" /> : !report ? (
        <div className="rounded-lg border border-dashed border-stone-200 bg-stone-50/60 px-4 py-6 text-center text-xs text-stone-500">
          {te.noReport}{data?.fixture ? te.fixture(data.fixture.samples, data.fixture.date) : ""}
        </div>
      ) : (
        <div className="space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p className="text-xs text-stone-400">
              {te.meta({ when: when(report.generated_at), samples: report.samples, domain: report.domain ? domains.labelOf(report.domain) : "", fixtureDate: report.fixture_date, model: report.model })}
              {report.dreamed_ops ? te.dreamedOps(report.dreamed_ops[1], report.dreamed_ops[0]) : ""}
            </p>
            <Select value={domain} onValueChange={setDomain} aria-label={tm.filterDomain}
              options={[{ value: ALL, label: tm.allDomains }, ...reportDomains.map((d) => ({ value: d, label: domains.labelOf(d) }))]} />
          </div>
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs">
              <thead className="text-2xs text-stone-400">
                <tr><th className="py-1 pr-3 font-medium">{te.col.variant}</th><th className="py-1 pr-3 font-medium">{te.col.samples}</th><th className="py-1 pr-3 font-medium">{te.col.reproposals}</th>
                  <Tooltip content={te.col.recallExplicitTip}><th className="cursor-help py-1 pr-3 font-medium">{te.col.recallExplicit}</th></Tooltip><Tooltip content={te.col.recallImplicitTip}><th className="cursor-help py-1 pr-3 font-medium">{te.col.recallImplicit}</th></Tooltip><th className="py-1 pr-3 font-medium">{te.col.triageAdds}</th><th className="py-1 pr-3 font-medium">{te.col.invalidJson}</th><th className="py-1 font-medium">{te.col.memoryChars}</th></tr>
              </thead>
              <tbody>{report.variants.map((v) => <VariantRow key={v.variant} v={v} m={pick(v)} d={pickDelta(v)} />)}</tbody>
            </table>
          </div>
          {degraded && (
            <div className="flex flex-wrap items-center gap-2 rounded-lg border border-amber-200 bg-amber-50/60 px-3 py-2 text-xs text-amber-800">
              <ShieldAlert className="h-3.5 w-3.5" />
              <span>{te.degraded}</span>
              {mode === "propose" && <Button className="ml-auto" variant="ghost" size="xs" loading={switching} onClick={() => void switchToShadow()}>{te.toShadow}</Button>}
            </div>
          )}
        </div>
      )}

      {online && (
        <div className="space-y-2">
          <p className="text-xs font-medium text-stone-700">{te.online}</p>
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs">
              <thead className="text-2xs text-stone-400">
                <tr><th className="py-1 pr-3 font-medium">{te.col.week}</th><th className="py-1 pr-3 font-medium">{te.col.proposals(CREATORS.map((c) => tm.labels.proposalCreator[c]).join(" / "))}</th>
                  <th className="py-1 pr-3 font-medium">{te.col.outcomes}</th><th className="py-1 pr-3 font-medium">{te.col.dream}</th><th className="py-1 font-medium">{te.col.decisions}</th></tr>
              </thead>
              <tbody>
                {online.weeks.map((w) => {
                  const all = Object.values(w.proposals);
                  const sum = (k: "approved" | "rejected" | "partially") => all.reduce((a, c) => a + c[k], 0);
                  const dropped = Object.values(w.dream.dropped).reduce((a, n) => a + n, 0);
                  return (
                    <tr key={w.week} className="border-t border-stone-100 text-stone-600">
                      <td className="py-1.5 pr-3 font-mono text-2xs text-stone-500">{w.week}</td>
                      <td className="py-1.5 pr-3">{CREATORS.map((c) => w.proposals[c]?.created ?? 0).join(" / ")}</td>
                      <td className="py-1.5 pr-3">{sum("approved")} / {sum("rejected")} / {sum("partially")}</td>
                      <td className="py-1.5 pr-3">{w.dream.runs}{w.dream.failed > 0 && <span className="text-rose-600">{te.failedN(w.dream.failed)}</span>} / {w.dream.proposed} / {dropped}</td>
                      <td className="py-1.5">{w.decisions.approved} / {w.decisions.rejected} / {w.decisions.later}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          <p className="text-xs text-stone-500">
            {te.reproposed(online.reproposed.reproposed_decisions, online.reproposed.rejected_decisions, online.reproposed.reproposed_todos, online.reproposed.rejected_todos)}
          </p>
          <div className="flex flex-wrap items-center gap-1 text-xs text-stone-500">
            <span>{te.injection}</span>
            {online.injection.map((i) => (
              <Badge key={i.domain} tone={i.chars > i.budget ? "warn" : "neutral"}>{domains.labelOf(i.domain)} {i.chars}/{i.budget}</Badge>
            ))}
          </div>
        </div>
      )}

      {answered.length > 0 && (
        <div className="flex flex-wrap items-center gap-1 text-xs text-stone-500">
          <span className="mr-1 font-medium text-stone-700">{te.nextInput}</span>
          {answered.map(([d, s]) => (
            <Badge key={d} tone="neutral">{domains.labelOf(d)} {te.nextInputHits(s.hits, s.answered, pct(s.hits / s.answered))}</Badge>
          ))}
        </div>
      )}
    </div>
  );
}
