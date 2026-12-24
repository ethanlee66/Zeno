import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronDown, ChevronRight, MoonStar, RefreshCw } from "lucide-react";
import { useDomains } from "../../domains";
import { fetchDreamRuns, runMemoryDream } from "../../memoryApi";
import { useT } from "../../i18n";
import {
  type DreamRun, type DreamRunsResponse,
} from "../../memoryTypes";
import { joinList } from "../../i18n/format";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { Badge, Button, Select, Skeleton, Switch, type BadgeTone } from "../ui";

const ALL = "all";
const STATUS_TONE: Record<DreamRun["status"], BadgeTone> = { ok: "success", skipped: "neutral", failed: "danger" };

const when = (iso: string) => iso.slice(0, 16).replace("T", " ");

function OpList({ title, ops }: { title: string; ops: { op: string; id?: string; note?: string }[] }) {
  const opLabels = useT().memory.dream.op;
  if (ops.length === 0) return null;
  return (
    <div className="space-y-0.5">
      <p className="text-2xs font-medium text-stone-500">{title}</p>
      {ops.map((o, i) => (
        <div key={`${o.op}-${o.id ?? i}-${i}`} className="flex flex-wrap items-center gap-1.5 text-xs text-stone-600">
          <Badge tone="neutral">{opLabels[o.op] ?? o.op}</Badge>
          {o.id && <span className="font-mono text-2xs text-stone-500">mem:{o.id}</span>}
          {o.note && <span className="text-stone-500">{o.note}</span>}
        </div>
      ))}
    </div>
  );
}

/** Nightly consolidation audit: per run when / mode / evidence / ops proposed, auto-applied and dropped (no fact text). */
export function DreamRunsLog({ onToast, onOpenProposal }: { onToast: ToastFn; onOpenProposal: (id: string) => void }) {
  const domains = useDomains();
  const tm = useT().memory;
  const td = tm.dream;
  const refreshLabel = useT().common.refresh;
  const [data, setData] = useState<DreamRunsResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [domain, setDomain] = useState(ALL);
  const [shadow, setShadow] = useState(false);
  const [running, setRunning] = useState(false);
  const [open, setOpen] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try { setData(await fetchDreamRuns(50)); }
    catch (err) { onToast(errMsg(err, td.loadFailed), { tone: "error" }); }
    finally { setLoading(false); }
  }, [onToast, td]);

  useEffect(() => { void load(); }, [load]);

  async function runNow() {
    setRunning(true);
    try {
      const res = await runMemoryDream(domain === ALL ? undefined : domain, shadow);
      onToast(td.started(joinList(res.domains.map((d) => domains.labelOf(d)))));
    } catch (err) { onToast(errMsg(err, td.startFailed), { tone: "error" }); }
    finally { setRunning(false); }
  }

  const runs = useMemo(() => (data?.runs ?? []).filter((r) => domain === ALL || r.domain === domain), [data, domain]);
  const domainOptions = [{ value: ALL, label: tm.allDomains }, ...domains.list.map((d) => ({ value: d.id, label: d.label }))];
  const mode = data?.mode;

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-xs text-stone-500">
          {mode ? td.modeLine(tm.labels.dreamMode[mode], data?.time) : ""}
        </p>
        <div className="flex flex-wrap items-center gap-2">
          <Select value={domain} onValueChange={setDomain} options={domainOptions} aria-label={tm.filterDomain} />
          <Switch checked={shadow} onCheckedChange={setShadow} label={td.shadowPreview} />
          <Button variant="ghost" size="sm" onClick={() => void load()} loading={loading}><RefreshCw className="h-3.5 w-3.5" />{refreshLabel}</Button>
          <Button variant="primary" size="sm" loading={running} disabled={mode === "off" && !shadow} onClick={() => void runNow()}>
            <MoonStar className="h-3.5 w-3.5" />{td.runNow}
          </Button>
        </div>
      </div>

      {loading && !data ? <Skeleton className="h-28 w-full rounded-lg" /> : runs.length === 0 ? (
        <div className="rounded-lg border border-dashed border-stone-200 bg-stone-50/60 px-4 py-6 text-center text-xs text-stone-500">{td.empty}</div>
      ) : (
        <div className="space-y-1.5">
          {runs.map((r) => {
            const key = `${r.at}-${r.domain}`;
            const expanded = open === key;
            const reason = r.reason ? tm.labels.dreamReason[r.reason] ?? r.reason : "";
            return (
              <div key={key} className="rounded-lg border border-stone-200/80 bg-white">
                <button type="button" className="flex w-full flex-wrap items-center gap-2 px-3 py-2 text-left" onClick={() => setOpen(expanded ? null : key)}>
                  {expanded ? <ChevronDown className="h-3.5 w-3.5 text-stone-400" /> : <ChevronRight className="h-3.5 w-3.5 text-stone-400" />}
                  <span className="text-xs text-stone-400">{when(r.at)}</span>
                  <span className="text-sm font-medium text-stone-800">{domains.labelOf(r.domain)}</span>
                  <Badge tone={r.mode === "shadow" ? "violet" : "neutral"}>{tm.labels.dreamMode[r.mode] ?? r.mode}</Badge>
                  {r.trigger === "manual" && <Badge tone="neutral">{td.manual}</Badge>}
                  <Badge tone={STATUS_TONE[r.status] ?? "neutral"}>{r.status === "ok" ? td.done : reason || r.status}</Badge>
                  <span className="ml-auto flex flex-wrap items-center gap-1 text-xs text-stone-500">
                    <span>{td.evidence(r.evidence, r.new_evidence)}</span>
                    <Badge tone="indigo">{r.mode === "shadow" ? td.willPropose : td.proposed} {r.content.length}</Badge>
                    <Badge tone="success">{td.touched} {r.mode === "shadow" ? r.touch.length : r.touch_applied}</Badge>
                    {r.drops.length > 0 && <Badge tone="warn">{td.dropped} {r.drops.length}</Badge>}
                  </span>
                </button>
                {expanded && (
                  <div className="space-y-2 border-t border-stone-100 px-3 py-2">
                    <p className="text-xs text-stone-500">
                      {td.detail({ since: r.since, evidence: r.evidence, history: r.history, dropped: r.dropped_evidence, chars: r.corpus_chars, modelOps: r.model_ops, archives: r.checkup_archives, secs: (r.duration_ms / 1000).toFixed(1) })}
                      {r.claimed_origin_ignored > 0 ? td.ignoredOrigin(r.claimed_origin_ignored) : ""}
                      {r.cursor_advanced ? td.cursorMoved : td.cursorStill}
                    </p>
                    {reason && r.status !== "ok" && <p className="text-xs text-stone-600">{reason}</p>}
                    <OpList title={r.mode === "shadow" ? td.wouldPropose : td.proposedTitle} ops={r.content.map((o) => ({ ...o, note: o.source === "checkup" ? td.checkupNote : undefined }))} />
                    <OpList title={r.mode === "shadow" ? td.wouldTouch : td.autoTouched(r.touch_applied)} ops={r.touch} />
                    <OpList title={td.droppedTitle} ops={r.drops.map((d) => ({ op: d.op, id: d.id, note: tm.labels.dreamDrop[d.reason] ?? d.reason }))} />
                    {r.habits && <p className="text-xs text-stone-600">{tm.habits.night(r.habits.learned, r.habits.reworded, r.habits.stopped)}</p>}
                    {r.proposal_id && (
                      <div className="flex items-center gap-2 text-xs text-stone-600">
                        <span>{td.proposalStatus[r.proposal_status ?? ""] ?? td.proposal}</span>
                        <Button variant="ghost" size="xs" onClick={() => onOpenProposal(r.proposal_id!)}>{tm.viewProposal}</Button>
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
