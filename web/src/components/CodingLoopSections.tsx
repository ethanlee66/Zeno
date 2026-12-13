// Coding Loop M3 sections for the task session approval card: pre-dispatch (locate first) and design-first review.
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { AlertCircle, ChevronRight, FileSearch, FileText, Loader2, MessageSquareText } from "lucide-react";
import { approveDesign, draftPreDispatchClarify, fetchDesign, reviseDesign } from "../api";
import { useT } from "../i18n";
import type { ActionProposal, DesignPhase, DesignResponse, PreDispatch } from "../types";
import { errMsg, useCopyFeedback } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { MarkdownBody } from "./MarkdownBody";
import { Badge, Button, Collapsible, CopyIcon, Dialog, DialogContent, DialogTitle, Textarea, type BadgeTone } from "./ui";

export const PREDISPATCH_ACTIVE = new Set<PreDispatch["status"]>(["queued", "running"]);
const PD_TONE: Record<PreDispatch["status"], BadgeTone> = {
  queued: "indigo", running: "indigo", ready: "success", needs_clarification: "warn", skipped: "neutral", error: "danger",
};

function CopyBtn({ text }: { text: string }) {
  const tp = useT().verify.predispatch;
  const c = useCopyFeedback(1400);
  return (
    <Button variant="ghost" size="xs" onClick={() => c.copy(text)} className="text-stone-500">
      <CopyIcon copied={c.copied} className="h-3 w-3" />{c.copied ? tp.copied : tp.copy}
    </Button>
  );
}

const Amber = ({ children }: { children: ReactNode }) => (
  <div className="flex items-start gap-1.5 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2 text-xs leading-relaxed text-amber-900">
    <AlertCircle className="mt-0.5 h-3 w-3 shrink-0 text-amber-600" /><span className="min-w-0">{children}</span>
  </div>
);

/** Result of the read-only pre-dispatch locate pass on a pending task session card. */
export function PreDispatchBlock({ proposal, formRepoPath, onProposal, onToast }: {
  proposal: ActionProposal; formRepoPath: string; onProposal: (next: ActionProposal) => void; onToast?: ToastFn;
}) {
  const tp = useT().verify.predispatch;
  const pd = proposal.predispatch;
  const [clarifying, setClarifying] = useState(false);
  if (!pd) return null;
  const tone: BadgeTone = PD_TONE[pd.status] ?? "neutral";
  const label = tp.status[pd.status] ?? pd.status;
  const active = PREDISPATCH_ACTIVE.has(pd.status);
  const contextFiles = proposal.payload.context_files ?? [];
  const reasonOf = new Map(pd.candidate_files.map((f) => [f.path, f.reason]));
  // When the located files are attached to the prompt, list them once under that label (with their reasons).
  const files = contextFiles.length ? contextFiles.map((path) => ({ path, reason: reasonOf.get(path) ?? "" })) : pd.candidate_files;

  async function clarify() {
    setClarifying(true);
    try { const res = await draftPreDispatchClarify(proposal.domain, proposal.id); onProposal(res.proposal); }
    catch (e) { onToast?.(errMsg(e, tp.clarifyFailed)); }
    finally { setClarifying(false); }
  }

  return (
    <div className="relative space-y-2 overflow-hidden rounded-lg border border-stone-200/80 bg-white px-3 py-2.5">
      {active && (
        <div aria-hidden="true" className="pointer-events-none absolute inset-x-0 top-0 h-[2px] overflow-hidden bg-indigo-100/70">
          <div className="zeno-sheen-bar h-full w-2/5 rounded-full bg-gradient-to-r from-transparent via-indigo-500/80 to-transparent" />
        </div>
      )}
      <div className="flex items-center gap-2">
        <FileSearch className="h-3.5 w-3.5 shrink-0 text-stone-400" />
        <span className="text-xs font-semibold text-stone-800">{tp.title}</span>
        <Badge tone={tone} ring>{active && <Loader2 className="mr-1 h-2.5 w-2.5 animate-spin" />}{label}</Badge>
      </div>
      {active && <p className="text-xs text-stone-400">{tp.scanning}</p>}
      {pd.repo_path && formRepoPath && pd.repo_path !== formRepoPath && <Amber>{tp.basedOn}<span className="font-mono">{pd.repo_path}</span>{tp.differs}</Amber>}
      {pd.status === "error" && pd.error && <div className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700">{pd.error}</div>}
      {pd.summary && <p className="text-sm leading-relaxed text-stone-700">{pd.summary}</p>}

      {files.length > 0 && (
        <div className="space-y-1">
          <div className="text-xs font-medium text-stone-500">{contextFiles.length ? tp.attachedFiles : tp.candidates}</div>
          <ul className="space-y-0.5">
            {files.map((f) => (
              <li key={f.path} className="flex min-w-0 items-baseline gap-2 text-xs">
                <span className="shrink-0 font-mono text-stone-800">{f.path}</span>
                {f.reason && <span className="min-w-0 truncate text-stone-500" title={f.reason}>{f.reason}</span>}
              </li>
            ))}
          </ul>
        </div>
      )}

      {pd.ambiguities.length > 0 && (
        <div className="space-y-1">
          <div className="text-xs font-medium text-stone-500">{tp.ambiguities}</div>
          <ul className="list-disc space-y-0.5 pl-4 text-xs leading-relaxed text-amber-800">{pd.ambiguities.map((a, i) => <li key={i}>{a}</li>)}</ul>
        </div>
      )}

      {pd.status === "needs_clarification" && (
        pd.clarify_draft_text ? (
          <div className="space-y-1">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-medium text-stone-500">{tp.clarifyDraft}</span>
              <CopyBtn text={pd.clarify_draft_text} />
            </div>
            <p className="whitespace-pre-wrap rounded-lg border border-stone-200/80 bg-stone-50/50 px-3 py-2 text-sm leading-relaxed text-stone-800">{pd.clarify_draft_text}</p>
            {pd.clarify_draft_id && <p className="text-xs text-stone-400">{tp.draftSaved}</p>}
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-2">
            <Button variant="secondary" size="xs" loading={clarifying} onClick={() => void clarify()}>
              {!clarifying && <MessageSquareText className="h-3 w-3" />}{clarifying ? tp.generating : tp.generate}
            </Button>
            {pd.clarify_error && <span className="text-xs text-rose-600">{pd.clarify_error}</span>}
          </div>
        )
      )}
    </div>
  );
}

export const isDesignGate = (p: DesignPhase | null | undefined): p is Exclude<DesignPhase, "implementing"> =>
  p === "design" || p === "design_ready" || p === "dispatching";

/** Executed card, design-first phase: plan review with approve / revise. */
export function DesignReviewSection({ proposal, onProposal, onStale, onToast }: {
  proposal: ActionProposal; onProposal: (next: ActionProposal) => void;
  /** Called when the server-side phase moved past what the card shows, so the card refreshes the proposal. */
  onStale: () => void; onToast?: ToastFn;
}) {
  const t = useT();
  const td = t.verify.design;
  const receiptPhase = proposal.receipt?.design_phase ?? null;
  const [design, setDesign] = useState<DesignResponse | null>(null);
  const [planOpen, setPlanOpen] = useState(true);
  const [dialog, setDialog] = useState<"approve" | "revise" | null>(null);
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  const staleRef = useRef(onStale);
  staleRef.current = onStale;

  const load = useCallback(async () => {
    try {
      const res = await fetchDesign(proposal.domain, proposal.id);
      if (!alive.current) return;
      setDesign(res);
      if (res.design_phase !== receiptPhase) staleRef.current();
    } catch { /* keep the last known state; the card's own refresh surfaces errors */ }
  }, [proposal.domain, proposal.id, receiptPhase]);

  useEffect(() => { void load(); }, [load]);
  const phase = receiptPhase;
  useEffect(() => {
    if (phase !== "design" && phase !== "dispatching") return;
    const t = window.setInterval(() => void load(), 6000);
    return () => window.clearInterval(t);
  }, [phase, load]);

  if (!isDesignGate(phase)) return null;
  const plan = phase === "design_ready" ? design?.plan ?? null : null;
  const warning = design?.design_warning ?? proposal.receipt?.design_warning ?? null;
  const reviseNote = note.trim();

  async function submit() {
    if (dialog === "revise" && !reviseNote) return;
    setBusy(true);
    try {
      const res = dialog === "approve"
        ? await approveDesign(proposal.domain, proposal.id, reviseNote ? { note: reviseNote } : {})
        : await reviseDesign(proposal.domain, proposal.id, reviseNote);
      onToast?.(res.message || (dialog === "approve" ? td.approved : td.revised));
      setDialog(null); setNote(""); setDesign(null);
      onProposal(res.proposal);
    } catch (e) { onToast?.(errMsg(e, dialog === "approve" ? td.approveFailed : td.reviseFailed)); }
    finally { if (alive.current) setBusy(false); }
  }

  return (
    <div className="relative space-y-2 overflow-hidden rounded-lg border border-stone-200/80 bg-white px-3 py-2.5">
      {phase !== "design_ready" && (
        <div aria-hidden="true" className="pointer-events-none absolute inset-x-0 top-0 h-[2px] overflow-hidden bg-indigo-100/70">
          <div className="zeno-sheen-bar h-full w-2/5 rounded-full bg-gradient-to-r from-transparent via-indigo-500/80 to-transparent" />
        </div>
      )}
      <div className="flex items-center gap-2">
        <FileText className="h-3.5 w-3.5 shrink-0 text-stone-400" />
        <span className="text-xs font-semibold text-stone-800">{td.title}</span>
        <Badge tone={phase === "design_ready" ? "warn" : "indigo"} ring>
          {phase !== "design_ready" && <Loader2 className="mr-1 h-2.5 w-2.5 animate-spin" />}{td.phase[phase]}
        </Badge>
        {plan && (
          <button type="button" onClick={() => setPlanOpen((v) => !v)} className="ml-auto inline-flex cursor-pointer items-center gap-1 text-xs font-medium text-stone-500 hover:text-stone-800">
            <ChevronRight className={`h-3 w-3 transition-transform duration-200 ${planOpen ? "rotate-90" : ""}`} />{planOpen ? td.collapsePlan : td.expandPlan}
          </button>
        )}
      </div>
      {phase === "design" && <p className="text-xs text-stone-400">{td.writing}</p>}
      {warning && <Amber>{warning}</Amber>}
      {phase === "design_ready" && (
        <>
          {!design ? <p className="text-xs text-stone-400">{td.loading}</p>
            : plan ? (
              <Collapsible open={planOpen}>
                <div className="max-h-96 overflow-auto rounded-lg border border-stone-200/80 bg-stone-50/50 px-3 py-2"><MarkdownBody markdown={plan} /></div>
              </Collapsible>
            )
            : <p className="text-xs text-stone-400">{td.unreadable}</p>}
          <div className="flex flex-wrap items-center gap-2 pt-0.5">
            <Button variant="primary" size="xs" disabled={busy} onClick={() => { setNote(""); setDialog("approve"); }}>{td.approveStart}</Button>
            <Button variant="secondary" size="xs" disabled={busy} onClick={() => { setNote(""); setDialog("revise"); }}>{td.revise}</Button>
          </div>
        </>
      )}

      <Dialog open={dialog !== null} onOpenChange={(v) => { if (!v && !busy) setDialog(null); }}>
        <DialogContent className="z-[60] max-w-md p-5" overlayClassName="z-[60]" aria-label={dialog === "approve" ? td.approveAria : td.revise}>
          <DialogTitle className="text-base font-semibold text-stone-900">{dialog === "approve" ? td.approveTitle : td.revise}</DialogTitle>
          <p className="mt-1.5 text-xs leading-relaxed text-stone-500">
            {dialog === "approve" ? td.approveDesc : td.reviseDesc}
          </p>
          <Textarea value={note} maxLength={800} rows={4} onChange={(e) => setNote(e.target.value)} autoFocus
            placeholder={dialog === "approve" ? td.notePlaceholder : td.revisePlaceholder} className="mt-3 resize-y p-2.5" />
          <div className="mt-1 text-right text-xs tabular-nums text-stone-400">{note.length}/800</div>
          <div className="mt-3 flex justify-end gap-2">
            <Button variant="secondary" size="md" disabled={busy} onClick={() => setDialog(null)}>{t.common.cancel}</Button>
            <Button variant="primary" size="md" loading={busy} disabled={dialog === "revise" && !reviseNote} onClick={() => void submit()}>
              {dialog === "approve" ? td.approveBtn : td.reviseBtn}
            </Button>
          </div>
        </DialogContent>
      </Dialog>
    </div>
  );
}
