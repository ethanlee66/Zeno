import { useEffect, useMemo, useState } from "react";
import { Check, X } from "lucide-react";
import { useDomains } from "../../domains";
import { approveMemoryOps, fetchMemoryFacts, rejectMemoryOps } from "../../memoryApi";
import { useT } from "../../i18n";
import {
  type EvidenceRef, type MemoryProposal, type ProposalOp, type ProposalOpStatus,
} from "../../memoryTypes";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { MarkdownBody } from "../MarkdownBody";
import { Badge, Button, Checkbox, SegmentedControl, useConfirm, type BadgeTone } from "../ui";

const PENDING = "pending_approval";
const STATUS_TONE: Record<MemoryProposal["status"], BadgeTone> = {
  pending_approval: "indigo", approved: "success", rejected: "neutral", partially_approved: "warn",
};
const OP_STATUS_TONE: Record<ProposalOpStatus, BadgeTone> = { pending: "indigo", approved: "success", rejected: "neutral", stale: "warn" };

function Evidence({ items }: { items: EvidenceRef[] }) {
  const quote = useT().memory.proposal.quote;
  if (items.length === 0) return null;
  return (
    <ul className="space-y-0.5 border-l-2 border-stone-200 pl-2">
      {items.map((e) => (
        <li key={e.src_id} className="text-xs text-stone-500">
          <span className="font-mono text-2xs text-stone-400">{e.src_id}</span>{e.excerpt && <span className="ml-1.5">{quote(e.excerpt)}</span>}
        </li>
      ))}
    </ul>
  );
}

/** One op of a memory proposal: what changes, the current text it is based on, origin and cited evidence. */
function OpBody({ op, current }: { op: ProposalOp; current: (id: string) => string | undefined }) {
  const tm = useT().memory;
  const tp = tm.proposal;
  const { op: o, by } = op.payload;
  const old = (id: string) => current(id) ?? tp.notFound(id);
  return (
    <div className="min-w-0 flex-1 space-y-1">
      <div className="flex flex-wrap items-center gap-1">
        <Badge tone="violet">{tp.op[o.op] ?? o.op}</Badge>
        {o.op === "append" && <Badge tone="indigo">{tm.labels.factKind[o.kind]}</Badge>}
        {o.op === "append" && o.until && <Badge tone="neutral">until {o.until}</Badge>}
        {o.op === "split_entity" && <Badge tone="indigo">{tm.labels.entity[o.entity]}</Badge>}
        {by && <Badge tone={by === "owner" ? "success" : "neutral"}>{tp.by(tm.labels.factOrigin[by])}</Badge>}
        <Badge tone={OP_STATUS_TONE[op.status]}>{tp.opStatus[op.status]}</Badge>
        {op.note && <span className="text-xs text-amber-700">{op.note}</span>}
      </div>
      {o.op === "append" && <p className="text-sm text-stone-800">{o.text}</p>}
      {o.op === "replace" && (
        <div className="space-y-0.5 text-sm">
          <p className="text-rose-700 line-through decoration-rose-300">{old(o.id)}</p>
          <p className="text-emerald-700">{o.text}</p>
          {o.reason && <p className="text-xs text-stone-500">{tp.reason(o.reason)}</p>}
        </div>
      )}
      {o.op === "archive" && (
        <div className="space-y-0.5 text-sm">
          <p className="text-stone-600">{old(o.id)}</p>
          {o.reason && <p className="text-xs text-stone-500">{tp.reason(o.reason)}</p>}
        </div>
      )}
      {o.op === "conflict" && (
        <div className="space-y-0.5 text-sm">
          <p className="text-amber-800">{o.text}</p>
          <p className="text-xs text-stone-500">{tp.involves(o.ids.map((id) => old(id)).join(" / "))}</p>
        </div>
      )}
      {o.op === "touch" && <p className="text-sm text-stone-600">{tp.seen(old(o.id), o.seen)}</p>}
      {o.op === "split_entity" && (
        <div className="space-y-0.5 text-sm">
          <p className="text-stone-800">
            {tp.quote(o.title)}{o.summary && <span className="text-stone-500">{tp.colon}{o.summary}</span>}
            {o.slug && <span className="ml-1.5 font-mono text-2xs text-stone-400">{o.entity === "person" ? "people" : "projects"}/{o.slug}</span>}
          </p>
          <p className="text-xs text-stone-500">{tp.splitMoves(o.ids.length)}</p>
          <ul className="list-disc space-y-0.5 pl-4 text-xs text-stone-600">{o.ids.map((id) => <li key={id}>{old(id)}</li>)}</ul>
        </div>
      )}
      {"evidence" in o && <Evidence items={o.evidence} />}
    </div>
  );
}

/** Memory proposals with per-op review: tick ops, approve / reject the selection, or reject everything. */
export function MemoryProposalCard({ proposals, onToast, onChanged, focusId }: {
  proposals: MemoryProposal[]; onToast: ToastFn; onChanged: () => Promise<void> | void; focusId?: string | null;
}) {
  const domains = useDomains();
  const tm = useT().memory;
  const tp = tm.proposal;
  const { confirm, dialog } = useConfirm();
  const [tab, setTab] = useState<"pending" | "history">("pending");
  const [selected, setSelected] = useState<Record<string, string[]>>({});
  const [busy, setBusy] = useState<string | null>(null);
  const [texts, setTexts] = useState<Record<string, string>>({});

  const pending = useMemo(() => proposals.filter((p) => p.status === PENDING), [proposals]);
  const shown = tab === "pending" ? pending : proposals.filter((p) => p.status !== PENDING);
  const scopes = useMemo(() => [...new Set(pending.filter((p) => p.ops?.length).map((p) => p.scope))].sort().join(","), [pending]);

  // Current text of lines that pending ops refer to (Replace / Archive / Conflict / Touch show "before").
  useEffect(() => {
    if (!scopes) return;
    let alive = true;
    void Promise.all(scopes.split(",").map((s) => fetchMemoryFacts(s, true).then((r) => [s, r.facts] as const).catch(() => [s, []] as const)))
      .then((rows) => {
        if (!alive) return;
        const map: Record<string, string> = {};
        for (const [s, facts] of rows) for (const f of facts) if (f.id) map[`${s}:${f.id}`] ??= f.text;
        setTexts(map);
      });
    return () => { alive = false; };
  }, [scopes, proposals]);

  useEffect(() => {
    if (!focusId) return;
    const p = proposals.find((x) => x.id === focusId);
    if (p) setTab(p.status === PENDING ? "pending" : "history");
    requestAnimationFrame(() => document.getElementById(`memory-proposal-${focusId}`)?.scrollIntoView({ behavior: "smooth", block: "start" }));
  }, [focusId, proposals]);

  const pendingOps = (p: MemoryProposal) => (p.ops ?? []).filter((o) => o.status === "pending").map((o) => o.id);
  const picked = (p: MemoryProposal) => (selected[p.id] ?? pendingOps(p)).filter((id) => pendingOps(p).includes(id));
  const toggle = (p: MemoryProposal, id: string, on: boolean) =>
    setSelected((s) => ({ ...s, [p.id]: on ? [...picked(p), id] : picked(p).filter((x) => x !== id) }));

  async function act(p: MemoryProposal, kind: "approve" | "reject" | "reject_all") {
    if (busy) return;
    if (kind === "reject_all" && !(await confirm({ title: tp.rejectAllTitle, description: tp.rejectAllDesc, confirmText: tp.rejectAll, tone: "danger" }))) return;
    const legacy = !p.ops?.length;
    const ids = legacy || kind === "reject_all" ? undefined : picked(p);
    setBusy(`${p.id}:${kind}`);
    try {
      if (kind === "approve") {
        const res = await approveMemoryOps(p.id, p.content_hash, ids);
        const ok = res.results?.filter((r) => r.outcome === "approved").length ?? 0;
        const skipped = (res.results?.length ?? 0) - ok;
        onToast(legacy ? tp.approvedLegacy(res.applied_path || p.title) : tp.approvedOps(ok, skipped));
      } else {
        await rejectMemoryOps(p.id, ids);
        onToast(kind === "reject_all" ? tp.rejectedAll : tp.rejectedPicked);
      }
      setSelected((s) => Object.fromEntries(Object.entries(s).filter(([k]) => k !== p.id)));
    } catch (err) { onToast(errMsg(err, kind === "approve" ? tp.approveFailed : tp.rejectFailed), { tone: "error" }); }
    finally { setBusy(null); await onChanged(); }
  }

  return (
    <div className="space-y-2.5">
      {dialog}
      <div className="flex items-center justify-between gap-2">
        <p className="text-xs text-stone-500">{tp.intro}</p>
        <SegmentedControl value={tab} onChange={(v) => setTab(v as "pending" | "history")}
          options={[{ value: "pending", label: tp.tabPending(pending.length) }, { value: "history", label: tp.tabHistory(proposals.length - pending.length) }]} />
      </div>
      {shown.length === 0 ? (
        <div className="rounded-lg border border-dashed border-stone-200 bg-stone-50/60 px-4 py-6 text-center text-xs text-stone-500">
          {tab === "pending" ? tp.emptyPending : tp.emptyHistory}
        </div>
      ) : shown.map((p) => {
        const ops = p.ops ?? [];
        const sel = picked(p);
        const isPending = p.status === PENDING;
        const current = (id: string) => texts[`${p.scope}:${id}`];
        return (
          <div key={p.id} id={`memory-proposal-${p.id}`}
            className={`space-y-2 rounded-xl border bg-stone-50/40 p-3.5 ${focusId === p.id ? "border-indigo-300 ring-2 ring-indigo-100" : "border-stone-200/90"}`}>
            <div className="flex flex-wrap items-center gap-2">
              <Badge tone="neutral">{p.scope === "global" ? tm.global : domains.labelOf(p.scope)}</Badge>
              <span className="text-sm font-medium text-stone-900">{p.title}</span>
              <Badge tone={STATUS_TONE[p.status]}>{tp.status[p.status]}</Badge>
              <span className="ml-auto text-xs text-stone-400">{tp.creator[p.created_by] ?? p.created_by} · {p.updated_at.slice(0, 16).replace("T", " ")}</span>
            </div>
            {p.reason && <p className="text-xs text-stone-500">{p.reason}</p>}
            {ops.length === 0 ? (
              <div className="rounded-lg border border-stone-200/80 bg-white px-3 py-2 text-xs text-stone-700"><MarkdownBody markdown={p.content} /></div>
            ) : (
              <div className="space-y-1.5">
                {ops.map((op) => (
                  <div key={op.id} className="flex items-start gap-2.5 rounded-lg border border-stone-200/80 bg-white px-3 py-2">
                    <Checkbox className="mt-0.5" checked={sel.includes(op.id)} disabled={!isPending || op.status !== "pending" || busy !== null}
                      onCheckedChange={(on) => toggle(p, op.id, on)} aria-label={tp.pickOp} />
                    <OpBody op={op} current={current} />
                  </div>
                ))}
              </div>
            )}
            {isPending && (
              <div className="flex flex-wrap items-center justify-end gap-1.5 pt-0.5">
                {ops.length > 0 && <span className="mr-auto text-xs text-stone-500">{tp.picked(sel.length, pendingOps(p).length)}</span>}
                <Button variant="ghost" size="sm" loading={busy === `${p.id}:reject_all`} disabled={busy !== null} onClick={() => void act(p, "reject_all")}><X className="h-3.5 w-3.5" />{tp.rejectAll}</Button>
                {ops.length > 0 && (
                  <Button variant="secondary" size="sm" loading={busy === `${p.id}:reject`} disabled={busy !== null || sel.length === 0} onClick={() => void act(p, "reject")}>{tp.rejectPicked}</Button>
                )}
                <Button variant="primary" size="sm" loading={busy === `${p.id}:approve`} disabled={busy !== null || (ops.length > 0 && sel.length === 0)} onClick={() => void act(p, "approve")}>
                  <Check className="h-3.5 w-3.5" />{ops.length > 0 ? tp.approvePicked : tp.approveLegacy}
                </Button>
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
