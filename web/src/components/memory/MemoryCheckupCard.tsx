import { useCallback, useEffect, useState } from "react";
import { ChevronDown, ChevronRight, Stethoscope } from "lucide-react";
import { fetchMemoryCheckup, runMemoryCheckup } from "../../memoryApi";
import { useT } from "../../i18n";
import {
  CHECKUP_ISSUE_ORDER,
  type CheckupIssueType, type CheckupReport,
} from "../../memoryTypes";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { Badge, Button, Skeleton, type BadgeTone } from "../ui";

const TONE: Partial<Record<CheckupIssueType, BadgeTone>> = {
  expired: "warn", duplicate: "warn", over_budget: "danger", unknown_domain: "danger", stale_conflict: "warn", missing_source: "neutral",
  broken_link: "danger", orphan_page: "warn", page_over_budget: "warn", duplicate_slug: "warn", legacy_pool: "warn",
};

/** Latest deterministic memory checkup: issue counts per scope, run-now, and links to the archive / split proposals it drafted. */
export function MemoryCheckupCard({ onToast, onOpenProposal, onChanged }: {
  onToast: ToastFn; onOpenProposal: (id: string) => void; onChanged?: () => Promise<void> | void;
}) {
  const tm = useT().memory;
  const tk = tm.checkup;
  const [report, setReport] = useState<CheckupReport | null>(null);
  const [weekly, setWeekly] = useState(true);
  const [loading, setLoading] = useState(true);
  const [running, setRunning] = useState(false);
  const [open, setOpen] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try { const res = await fetchMemoryCheckup(); setReport(res.report); setWeekly(res.weekly_enabled !== false); }
    catch (err) { onToast(errMsg(err, tk.loadFailed), { tone: "error" }); }
    finally { setLoading(false); }
  }, [onToast, tk]);

  useEffect(() => { void load(); }, [load]);

  async function runNow() {
    setRunning(true);
    try {
      const res = await runMemoryCheckup();
      setReport(res.report);
      const n = res.report?.scopes.reduce((a, s) => a + s.issues.length, 0) ?? 0;
      onToast(tk.done(n));
      await onChanged?.();
    } catch (err) { onToast(errMsg(err, tk.failed), { tone: "error" }); }
    finally { setRunning(false); }
  }

  const labelOf = (scope: string) => report?.scopes.find((s) => s.scope === scope)?.label ?? scope;

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-xs text-stone-500">
          {tk.intro(weekly)}
        </p>
        <Button variant="primary" size="sm" loading={running} onClick={() => void runNow()}><Stethoscope className="h-3.5 w-3.5" />{tk.runNow}</Button>
      </div>

      {loading && !report ? <Skeleton className="h-28 w-full rounded-lg" /> : !report ? (
        <div className="rounded-lg border border-dashed border-stone-200 bg-stone-50/60 px-4 py-6 text-center text-xs text-stone-500">{tk.never}</div>
      ) : (
        <>
          <p className="text-xs text-stone-400">{tk.latest(report.generated_at.slice(0, 16).replace("T", " "))}</p>
          {report.proposals.length > 0 && (
            <div className="space-y-1.5 rounded-lg border border-indigo-200/80 bg-indigo-50/40 px-3 py-2">
              <p className="text-xs font-medium text-stone-700">{tk.proposals}</p>
              {report.proposals.map((p) => (
                <div key={p.proposal_id} className="flex flex-wrap items-center gap-2 text-xs text-stone-600">
                  <Badge tone="neutral">{labelOf(p.scope)}</Badge>
                  <span>{tk.opsPending(p.ops)}</span><Badge tone="neutral">{tk.proposalStatus[p.status] ?? p.status}</Badge>
                  <Button className="ml-auto" variant="ghost" size="xs" onClick={() => onOpenProposal(p.proposal_id)}>{tm.viewProposal}</Button>
                </div>
              ))}
            </div>
          )}
          {(report.errors?.length ?? 0) > 0 && <p className="text-xs text-rose-600">{tk.someFailed(report.errors ?? [])}</p>}
          <div className="space-y-1.5">
            {report.scopes.map((s) => {
              const expanded = open === s.scope;
              const types = CHECKUP_ISSUE_ORDER.filter((t) => s.counts[t]);
              return (
                <div key={s.scope} className="rounded-lg border border-stone-200/80 bg-white">
                  <button type="button" className="flex w-full flex-wrap items-center gap-2 px-3 py-2 text-left" disabled={s.issues.length === 0}
                    onClick={() => setOpen(expanded ? null : s.scope)}>
                    {s.issues.length > 0 ? (expanded ? <ChevronDown className="h-3.5 w-3.5 text-stone-400" /> : <ChevronRight className="h-3.5 w-3.5 text-stone-400" />) : <span className="w-3.5" />}
                    <span className="text-sm font-medium text-stone-800">{s.label}</span>
                    <span className="text-xs text-stone-400">{tk.scopeStats(s.facts, s.chars, s.max_chars, s.normalized_ids)}</span>
                    <span className="ml-auto flex flex-wrap gap-1">
                      {types.length === 0 ? <Badge tone="success">{tk.clean}</Badge> : types.map((t) => <Badge key={t} tone={TONE[t] ?? "neutral"}>{tm.labels.checkupIssue[t]} {s.counts[t]}</Badge>)}
                    </span>
                  </button>
                  {expanded && (
                    <ul className="space-y-0.5 border-t border-stone-100 px-3 py-2">
                      {s.issues.map((i, idx) => (
                        <li key={`${i.type}-${i.id ?? i.page ?? idx}-${idx}`} className="flex flex-wrap items-center gap-1.5 text-xs text-stone-600">
                          <Badge tone={TONE[i.type] ?? "neutral"}>{tm.labels.checkupIssue[i.type] ?? i.type}</Badge>
                          {i.target && s.scope === "global" && <span className="text-stone-400">{tm.labels.target[i.target]}</span>}
                          {i.id && <span className="font-mono text-2xs text-stone-500">mem:{i.id}</span>}
                          {i.page && <span className="font-mono text-2xs text-stone-500">{i.page}</span>}
                          <span>{i.detail}</span>
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              );
            })}
          </div>
        </>
      )}
    </div>
  );
}
