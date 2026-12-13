import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { AlertCircle, ChevronRight, FileText, PlayCircle, RotateCcw, ShieldCheck, ShieldOff, XCircle } from "lucide-react";
import { dismissVerification, fetchVerification, runVerification, sendVerificationFix } from "../api";
import { tr, useT } from "../i18n";
import type { ActionProposal, GateResult, SpecCheck, VerificationNote, VerificationRecord, VerificationResponse, VerificationState } from "../types";
import { joinList } from "../i18n/format";
import { errMsg, useCopyFeedback } from "../utils/common";
import { formatWhen } from "../utils/todoMeta";
import type { ToastFn } from "../utils/useTodoActions";
import { cn } from "../utils/cn";
import { MarkdownBody } from "./MarkdownBody";
import { Badge, Button, Collapsible, CopyIcon, Dialog, DialogContent, DialogTitle, SegmentedControl, Skeleton, Textarea, Tooltip, useConfirm, type BadgeTone } from "./ui";

/** Backend cap on an owner note (`proposals::FEEDBACK_MAX_CHARS`). */
export const NOTE_MAX = 500;

const FAST_POLL = new Set<VerificationState>([
  "queued", "collecting_diff", "running_gates", "running_review", "building_delivery",
  "dispatching_fix", "passed", "passed_with_notes", "skipped_no_diff", "needs_fix",
]);
const ATTENTION = new Set<VerificationState>(["blocked", "escalated", "error"]);

type Tab = "evidence" | "issues" | "pr" | "reply";
type NoteDialog = "fix" | "dismiss" | null;
type Busy = "run" | "trust" | "fix" | "dismiss" | null;

function stateTone(s: VerificationState | null | undefined): BadgeTone {
  if (!s) return "neutral";
  if (s === "ready") return "success";
  if (s === "error" || s === "blocked") return "danger";
  if (s === "escalated" || s === "waiting_session") return "warn";
  return "indigo";
}
function fmtMs(ms: number): string {
  if (ms < 1000) return `${ms}ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)}s`;
  return `${Math.floor(ms / 60_000)}m${Math.round((ms % 60_000) / 1000)}s`;
}
const GATE_TONE: Record<GateResult["status"], BadgeTone> = {
  passed: "success", failed: "danger", timed_out: "warn", inconclusive: "warn", skipped: "neutral",
};
const CHECK_TONE: Record<SpecCheck["status"], BadgeTone> = { met: "success", partial: "warn", missing: "danger" };

/** Session-folder card ⇒ its verification is the non-code review (mirrors `verify::general::session_dir_of`). */
export const isGeneralCard = (p: ActionProposal) => p.payload.workspace_kind === "session_dir" && !!p.receipt?.session_dir?.trim();

function capsuleText(rec: VerificationRecord | null, fallback: ActionProposal["receipt"]): { text: string; state: VerificationState | null } {
  const tv = tr().verify.panel;
  const state = rec?.state ?? fallback?.verification_state ?? null;
  const parts: string[] = [];
  if (state) parts.push(tv.state[state] ?? state);
  const round = rec?.rounds[rec.rounds.length - 1];
  if (round && round.gates.length) {
    const ran = round.gates.filter((g) => !g.skipped);
    parts.push(tv.gatesPassed(ran.filter((g) => g.passed).length, ran.length));
  }
  const verdict = round?.review?.verdict ?? fallback?.verification_verdict;
  if (verdict) parts.push(tv.verdict[verdict]);
  const risk = rec?.risk_tier ?? fallback?.risk_tier;
  if (risk) parts.push(tv.risk(risk));
  return { text: parts.join(" · "), state };
}

function CopyBtn({ text, label }: { text: string; label?: string }) {
  const copyLabel = useT().verify.panel.copy;
  const c = useCopyFeedback(1400);
  return (
    <Button variant="ghost" size="xs" onClick={() => c.copy(text)} className="text-stone-500">
      <CopyIcon copied={c.copied} className="h-3 w-3" />{label ?? copyLabel}
    </Button>
  );
}

function GateRow({ gate }: { gate: GateResult }) {
  const tv = useT().verify.panel;
  const [open, setOpen] = useState(false);
  const tone = GATE_TONE[gate.status] ?? GATE_TONE.skipped;
  const label = tv.gate[gate.status] ?? tv.gate.skipped;
  return (
    <div className="border-t border-stone-100 first:border-t-0">
      <button type="button" onClick={() => setOpen((v) => !v)} className="flex w-full cursor-pointer items-center gap-2 px-2.5 py-1.5 text-left text-xs transition-colors hover:bg-stone-50">
        <ChevronRight className={`h-3 w-3 shrink-0 text-stone-400 transition-transform duration-200 ${open ? "rotate-90" : ""}`} />
        <span className="shrink-0 font-medium text-stone-800">{gate.name}</span>
        <span className="min-w-0 flex-1 truncate font-mono text-stone-500" title={gate.cmd.join(" ")}>{gate.cmd.join(" ")}</span>
        <span className="shrink-0 tabular-nums text-stone-400">{gate.exit_code ?? "–"} · {fmtMs(gate.duration_ms)}</span>
        <Badge tone={tone} ring>{label}</Badge>
      </button>
      <Collapsible open={open} mountOnFirstOpen>
        <div className="space-y-1 px-2.5 pb-2">
          {(gate.skip_reason || gate.summary) && <p className="text-xs text-stone-600">{gate.skip_reason || gate.summary}</p>}
          {gate.tail_log ? <pre className="max-h-60 overflow-auto rounded-md bg-stone-900 p-2 font-mono text-xs leading-relaxed whitespace-pre-wrap text-stone-100">{gate.tail_log}</pre> : <p className="text-xs text-stone-400">{tv.noLog}</p>}
        </div>
      </Collapsible>
    </div>
  );
}

const Section = ({ title, children }: { title: string; children: ReactNode }) => (
  <div className="space-y-1"><div className="text-xs font-medium text-stone-500">{title}</div>{children}</div>
);
/** Optional owner note (≤ 500 chars) with counter and the memory-drafting hint; shared by dismiss / send-back / card reject. */
export function NoteField({ value, onChange, placeholder, disabled }: { value: string; onChange: (v: string) => void; placeholder: string; disabled?: boolean }) {
  const tv = useT().verify.panel;
  return (
    <div className="mt-3 space-y-1">
      <Textarea value={value} maxLength={NOTE_MAX} rows={4} disabled={disabled} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} className="resize-y p-2.5" />
      <div className="flex items-start justify-between gap-3 text-xs">
        <span className="leading-relaxed text-stone-400">{tv.noteMemoryHint}</span>
        <span className={cn("shrink-0 tabular-nums", value.length >= NOTE_MAX ? "text-amber-600" : "text-stone-400")}>{value.length}/{NOTE_MAX}</span>
      </div>
    </div>
  );
}

function ChecklistRow({ check, index }: { check: SpecCheck; index: number }) {
  const tv = useT().verify.panel;
  return (
    <li className="flex gap-2 px-2.5 py-1.5">
      <span className="w-4 shrink-0 pt-0.5 text-right font-mono text-xs tabular-nums text-stone-400">{index + 1}</span>
      <div className="min-w-0 flex-1 space-y-0.5">
        <div className="flex items-start justify-between gap-2">
          <span className="min-w-0 break-words text-xs font-medium text-stone-800">{check.requirement}</span>
          <Badge tone={CHECK_TONE[check.status] ?? "neutral"} ring className="shrink-0">{tv.check[check.status] ?? check.status}</Badge>
        </div>
        {check.evidence && <p className="break-words text-xs leading-relaxed text-stone-500">{check.evidence}</p>}
      </div>
    </li>
  );
}

/** Per-item results of a non-code review; `checks` is undefined until the round has a review. */
function SpecChecklist({ checks, hasRound }: { checks: SpecCheck[] | undefined; hasRound: boolean }) {
  const tv = useT().verify.panel;
  if (!checks) return hasRound ? <p className="text-xs text-stone-400">{tv.reviewPending}</p> : null;
  if (!checks.length) return <p className="text-xs text-stone-400">{tv.noChecks}</p>;
  return (
    <ol className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/80">
      {checks.map((c, i) => <ChecklistRow key={i} check={c} index={i} />)}
    </ol>
  );
}

function NotesHistory({ notes }: { notes: VerificationNote[] }) {
  const tv = useT().verify.panel;
  if (!notes.length) return null;
  return (
    <Section title={tv.notesTitle}>
      <ul className="space-y-1">
        {[...notes].reverse().map((n, i) => (
          <li key={`${n.at}-${i}`} className="rounded-md bg-stone-50/80 px-2.5 py-1.5 text-xs">
            <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-stone-400">
              <span className="font-medium text-stone-700">{tv.noteAction[n.action] ?? n.action}</span>
              <span>{tv.noteRound(n.round + 1)}</span>
              <span>{formatWhen(n.at, true)}</span>
            </div>
            <p className={cn("mt-0.5 break-words leading-relaxed", n.note ? "text-stone-700" : "text-stone-400")}>{n.note || tv.noteEmpty}</p>
          </li>
        ))}
      </ul>
    </Section>
  );
}

const BulletList = ({ items, empty, cls }: { items: string[]; empty: string; cls?: string }) =>
  items.length ? <ul className={cn("list-disc space-y-0.5 pl-4 text-xs leading-relaxed", cls ?? "text-stone-700")}>{items.map((t, i) => <li key={i}>{t}</li>)}</ul> : <p className="text-xs text-stone-400">{empty}</p>;

export function VerificationPanel({ proposal, onToast, runBlockedReason }: {
  proposal: ActionProposal; onToast?: ToastFn;
  /** Set while the design-first phase is active: running verification is not offered (backend 409s). */
  runBlockedReason?: string | null;
}) {
  const t = useT();
  const tv = t.verify.panel;
  const receipt = proposal.receipt;
  const initState = receipt?.verification_state ?? null;
  const [open, setOpen] = useState(() => !!initState && ATTENTION.has(initState));
  const [data, setData] = useState<VerificationResponse | null>(null);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>("evidence");
  const [busy, setBusy] = useState<Busy>(null);
  const [noteDialog, setNoteDialog] = useState<NoteDialog>(null);
  const [note, setNote] = useState("");
  const [reportOpen, setReportOpen] = useState(false);
  const { confirm, dialog } = useConfirm();
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);

  const load = useCallback(async () => {
    try {
      const res = await fetchVerification(proposal.domain, proposal.id);
      if (!alive.current) return;
      setData(res); setLoadErr(null);
    } catch (e) { if (alive.current) setLoadErr(errMsg(e, tr().verify.panel.loadFailed)); }
  }, [proposal.domain, proposal.id]);

  const rec = data?.verification ?? null;
  const state = rec?.state ?? null;
  useEffect(() => { if (open) void load(); }, [open, load]);
  useEffect(() => {
    if (!open || !state) return;
    let delay = 0;
    if (FAST_POLL.has(state)) delay = 4000;
    else if (state === "waiting_session") delay = 15000;
    if (!delay) return;
    const t = window.setTimeout(() => void load(), delay);
    return () => window.clearTimeout(t);
  }, [open, state, data, load]);

  const applyRecord = (v: VerificationRecord) => setData((d) => (d ? { ...d, verification: v } : d));
  const act = async (kind: Busy, fn: () => Promise<void>) => {
    setBusy(kind);
    try { await fn(); await load(); } catch (e) { onToast?.(errMsg(e, tv.actionFailed)); } finally { if (alive.current) setBusy(null); }
  };
  const doRun = (trust = false) => act(trust ? "trust" : "run", async () => {
    const res = await runVerification(proposal.domain, proposal.id, trust ? { trust_modified_scripts: true } : {});
    applyRecord(res.verification); setOpen(true); onToast?.(tv.queued);
  });
  const doTrust = async () => {
    if (await confirm({ title: tv.trustTitle, description: tv.trustDesc, confirmText: tv.trustConfirm, tone: "danger" })) void doRun(true);
  };
  const openNote = (kind: Exclude<NoteDialog, null>) => { setNote(""); setNoteDialog(kind); };
  const noteBody = () => (note.trim() ? { note: note.trim() } : {});
  const doFix = () => act("fix", async () => {
    const res = await sendVerificationFix(proposal.domain, proposal.id, noteBody());
    applyRecord(res.verification); setNoteDialog(null); setNote(""); onToast?.(res.message || tv.fixSent);
  });
  const doDismiss = () => act("dismiss", async () => {
    const res = await dismissVerification(proposal.domain, proposal.id, noteBody());
    applyRecord(res.verification); setNoteDialog(null); setNote(""); onToast?.(tv.dismissed);
  });

  const capsule = capsuleText(rec, receipt);
  const general = rec ? rec.kind === "general" : isGeneralCard(proposal);
  const inProgress = !!state && (FAST_POLL.has(state) || state === "waiting_session");
  const round = rec?.rounds[rec.rounds.length - 1] ?? null;
  const review = round?.review ?? null;
  const delivery = rec?.delivery ?? null;
  const issueCount = review?.blocking_issues.length ?? 0;
  const autoFixCount = rec?.rounds.filter((r) => r.auto_dispatched).length ?? 0;
  // The spread alert may already be surfaced in delivery.warnings; don't repeat it.
  const spreadAlert = round?.spread_alert && !delivery?.warnings.includes(round.spread_alert) ? round.spread_alert : null;
  const hardFails = round?.hard_fails ?? [];
  const notes = rec?.notes ?? [];
  const tabs: { value: Tab; label: string; count?: number }[] = general
    ? [
      { value: "evidence", label: tv.tabChecklist },
      { value: "issues", label: tv.tabIssues, count: issueCount || undefined },
      ...(delivery?.reply_draft_text ? [{ value: "reply" as Tab, label: tv.tabReply }] : []),
    ]
    : [
      { value: "evidence", label: tv.tabEvidence },
      { value: "issues", label: tv.tabIssues, count: issueCount || undefined },
      { value: "pr", label: tv.tabPr },
      { value: "reply", label: tv.tabReply },
    ];
  const activeTab: Tab = tabs.some((x) => x.value === tab) ? tab : "evidence";
  const dismissBusy = busy === "dismiss", fixBusy = busy === "fix", dialogBusy = noteDialog !== null && busy === noteDialog;
  let dialogTitle = tv.fixTitle, dialogDesc = general ? tv.fixDescGeneral : tv.fixDesc;
  if (noteDialog === "dismiss") {
    dialogTitle = general ? tv.dismissTitleGeneral : tv.dismissTitle;
    dialogDesc = general ? tv.dismissDescGeneral : tv.dismissDesc;
  }

  return (
    <div className="relative overflow-hidden rounded-lg border border-stone-200/80 bg-white">
      {inProgress && (
        <div aria-hidden="true" className="pointer-events-none absolute inset-x-0 top-0 h-[2px] overflow-hidden bg-indigo-100/70">
          <div className="zeno-sheen-bar h-full w-2/5 rounded-full bg-gradient-to-r from-transparent via-indigo-500/80 to-transparent" />
        </div>
      )}
      <button type="button" onClick={() => setOpen((v) => !v)} className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left transition-colors hover:bg-stone-50/70">
        <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-stone-400" />
        <span className="text-xs font-semibold text-stone-800">{tv.title}</span>
        {capsule.text && <Badge tone={stateTone(capsule.state)} ring className="min-w-0 truncate">{capsule.text}</Badge>}
        {rec?.mode === "active" && <Badge tone="violet" ring className="shrink-0">{tv.autoFix}</Badge>}
        <span className="ml-auto"><ChevronRight className={`h-3.5 w-3.5 text-stone-400 transition-transform duration-200 ${open ? "rotate-90" : ""}`} /></span>
      </button>

      <Collapsible open={open} mountOnFirstOpen>
        <div className="space-y-2.5 border-t border-stone-100 px-3 py-2.5">
          {!data && !loadErr && <Skeleton className="h-16 w-full" />}
          {loadErr && <div className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700">{loadErr}</div>}
          {data && !rec && !runBlockedReason && <p className="text-xs text-stone-500">{general ? tv.notRunGeneral(!!data.general_enabled) : tv.notRun(data.enabled)}</p>}

          {rec && (
            <>
              {delivery?.headline && <p className="text-sm font-medium text-stone-800">{delivery.headline}</p>}
              {state === "error" && rec.last_error && <div className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700">{rec.last_error}</div>}
              {!!delivery?.warnings.length && (
                <div className="space-y-0.5 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2 text-xs text-amber-900">
                  {delivery.warnings.map((w, i) => <div key={i} className="flex items-start gap-1.5"><AlertCircle className="mt-0.5 h-3 w-3 shrink-0 text-amber-600" />{w}</div>)}
                </div>
              )}

              {hardFails.length > 0 && (
                <div role="alert" className="space-y-0.5 rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700">
                  <div className="font-medium">{tv.hardFailTitle}</div>
                  {hardFails.map((h) => <div key={h} className="flex items-start gap-1.5"><XCircle className="mt-0.5 h-3 w-3 shrink-0 text-rose-500" />{tv.hardFail[h] ?? h}</div>)}
                </div>
              )}

              <SegmentedControl<Tab> value={activeTab} onChange={setTab} options={tabs} />

              {activeTab === "evidence" && general && (
                <div className="space-y-2.5">
                  {round ? (
                    <div className="flex flex-wrap items-center gap-1.5 text-xs text-stone-400">
                      <span>{tv.generalRoundInfo(round.round, rec.current_round, rec.max_fix_rounds)}</span>
                      {(round.delivery_round ?? 0) > 0 && <span>· {tv.reviewedDelivery((round.delivery_round ?? 0) + 1)}</span>}
                      {autoFixCount > 0 && <Badge tone="violet" ring>{autoFixCount > 1 ? tv.autoFixN(autoFixCount) : tv.autoFix}</Badge>}
                    </div>
                  ) : <p className="text-xs text-stone-400">{tv.noEvidence}</p>}
                  <SpecChecklist checks={review?.spec_checks} hasRound={!!round} />
                  {review && review.unverified_gaps.length > 0 && <Section title={tv.gaps}><BulletList items={review.unverified_gaps} empty={tv.none} cls="text-amber-800" /></Section>}
                </div>
              )}

              {activeTab === "evidence" && !general && (
                <div className="space-y-2.5">
                  {round ? (
                    <>
                      <div className="flex flex-wrap items-center gap-1.5 text-xs text-stone-600">
                        <span>{tv.filesChanged(round.diff.total_files)}</span>
                        <span className="font-mono text-emerald-700">+{round.diff.insertions}</span>
                        <span className="font-mono text-rose-700">−{round.diff.deletions}</span>
                        <span className="text-stone-400">{tv.roundInfo(round.round, rec.current_round, rec.max_fix_rounds)}</span>
                        {autoFixCount > 0 && <Badge tone="violet" ring>{autoFixCount > 1 ? tv.autoFixN(autoFixCount) : tv.autoFix}</Badge>}
                      </div>
                      {spreadAlert && (
                        <div className="flex items-start gap-1.5 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2 text-xs text-amber-900">
                          <AlertCircle className="mt-0.5 h-3 w-3 shrink-0 text-amber-600" /><span>{spreadAlert}</span>
                        </div>
                      )}
                      {round.dirty_files.length > 0 && (
                        <div className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700">
                          <div className="font-medium">{tv.dirty(round.dirty_files.length)}</div>
                          <div className="mt-1 space-y-0.5 font-mono">{round.dirty_files.slice(0, 8).map((f) => <div key={f.path} className="truncate" title={f.path}>{f.code} {f.path}</div>)}</div>
                        </div>
                      )}
                      {round.paused_gates.map((g) => (
                        <div key={g.name} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2 text-xs text-amber-900">
                          <div className="min-w-0"><span className="font-medium">{tv.paused(g.name)}</span>{g.reason}<div className="truncate font-mono text-amber-800/80" title={g.cmd.join(" ")}>{g.cmd.join(" ")}</div></div>
                          <Button variant="secondary" size="xs" loading={busy === "trust"} disabled={busy !== null || inProgress || !!runBlockedReason} onClick={() => void doTrust()}>{tv.trustRun}</Button>
                        </div>
                      ))}
                      <div className="overflow-hidden rounded-lg border border-stone-200/80">
                        {round.gates.length ? round.gates.map((g) => <GateRow key={g.name} gate={g} />) : <p className="px-2.5 py-2 text-xs text-stone-400">{tv.noGates}</p>}
                      </div>
                    </>
                  ) : <p className="text-xs text-stone-400">{tv.noEvidence}</p>}
                  {rec.risk_reasons.length > 0 && <Section title={tv.riskTitle(rec.risk_tier)}><BulletList items={rec.risk_reasons} empty="" /></Section>}
                  {review && (
                    <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                      <Section title={tv.verified}><BulletList items={review.verified_claims} empty={tv.none} cls="text-emerald-800" /></Section>
                      <Section title={tv.gaps}><BulletList items={review.unverified_gaps} empty={tv.none} cls="text-amber-800" /></Section>
                    </div>
                  )}
                </div>
              )}

              {activeTab === "issues" && (
                <div className="space-y-2">
                  {!review && <p className="text-xs text-stone-400">{tv.reviewPending}</p>}
                  {review?.blocking_issues.map((b) => (
                    <div key={b.id} className="space-y-1 rounded-lg border border-rose-200/80 bg-rose-50/40 px-3 py-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <Badge tone={b.severity === "critical" ? "danger" : "warn"} ring>{b.severity}</Badge>
                        <Badge tone="neutral" ring>{b.category}</Badge>
                        <span className="text-sm font-medium text-stone-900">{b.title}</span>
                      </div>
                      {general ? (
                        b.file && <div className="flex min-w-0 items-center gap-1 text-xs text-stone-500"><FileText className="h-3 w-3 shrink-0 text-stone-400" /><span className="truncate" title={b.file}>{tv.deliverableFile(b.file)}</span></div>
                      ) : <div className="font-mono text-xs text-stone-500">{b.file}{b.line ? `:${b.line}` : ""}</div>}
                      <p className="text-xs leading-relaxed text-stone-700">{b.evidence}</p>
                      {b.fix_hint && <p className="text-xs leading-relaxed text-stone-500">{tv.fixHint(b.fix_hint)}</p>}
                    </div>
                  ))}
                  {review && !review.blocking_issues.length && <p className="text-xs text-stone-500">{tv.noBlocking}</p>}
                  {review && <Section title={tv.advisory}><BulletList items={review.advisory_notes} empty={tv.none} /></Section>}
                  {!!review?.refuted?.length && <p className="text-xs text-stone-400">{tv.refuted(review.refuted.length, joinList(review.refuted))}</p>}
                </div>
              )}

              {activeTab === "pr" && (
                delivery?.pr_draft ? (
                  <div className="space-y-2">
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-stone-900">{delivery.pr_draft.title}</div>
                        <div className="font-mono text-xs text-stone-500">{delivery.pr_draft.head} → {delivery.pr_draft.base}</div>
                      </div>
                      <div className="flex shrink-0"><CopyBtn text={delivery.pr_draft.title} label={tv.copyTitle} /><CopyBtn text={delivery.pr_draft.body} label={tv.copyBody} /></div>
                    </div>
                    <div className="max-h-80 overflow-auto rounded-lg border border-stone-200/80 bg-stone-50/50 px-3 py-2"><MarkdownBody markdown={delivery.pr_draft.body} /></div>
                    <p className="text-xs text-stone-400">{tv.prDraftNote}</p>
                  </div>
                ) : <p className="text-xs text-stone-400">{delivery ? tv.noPrDraft : tv.noDelivery}</p>
              )}

              {activeTab === "reply" && (
                delivery?.reply_draft_text ? (
                  <div className="space-y-1.5">
                    <div className="flex justify-end"><CopyBtn text={delivery.reply_draft_text} /></div>
                    <p className="whitespace-pre-wrap rounded-lg border border-stone-200/80 bg-stone-50/50 px-3 py-2 text-sm leading-relaxed text-stone-800">{delivery.reply_draft_text}</p>
                    <p className="text-xs text-stone-400">{tv.replySaved}</p>
                  </div>
                ) : <p className="text-xs text-stone-400">{delivery?.reply_draft_error || (delivery ? tv.noReply : tv.noDelivery)}</p>
              )}

              <NotesHistory notes={notes} />

              {delivery?.summary_markdown && (
                <div>
                  <button type="button" onClick={() => setReportOpen((v) => !v)} className="inline-flex cursor-pointer items-center gap-1 text-xs font-medium text-stone-500 hover:text-stone-800">
                    <ChevronRight className={`h-3 w-3 transition-transform duration-200 ${reportOpen ? "rotate-90" : ""}`} />{tv.fullReport}
                  </button>
                  <Collapsible open={reportOpen} mountOnFirstOpen>
                    <div className="mt-1.5 max-h-96 overflow-auto rounded-lg border border-stone-200/80 bg-stone-50/50 px-3 py-2"><MarkdownBody markdown={delivery.summary_markdown} /></div>
                  </Collapsible>
                </div>
              )}
            </>
          )}

          {data && (
            <div className="flex flex-wrap items-center gap-2 pt-0.5">
              {runBlockedReason ? <span className="text-xs text-stone-400">{runBlockedReason}</span> : (
                <Button variant="secondary" size="xs" loading={busy === "run"} disabled={busy !== null || inProgress} onClick={() => void doRun()}>
                  {busy !== "run" && (rec ? <RotateCcw className="h-3 w-3" /> : <PlayCircle className="h-3 w-3" />)}{rec ? tv.rerun : tv.run}
                </Button>
              )}
              {(data.can_fix || data.fix_block_reason) && rec && (
                <Tooltip content={data.fix_block_reason ?? undefined} disabled={data.can_fix || !data.fix_block_reason}>
                  <span className="inline-flex">
                    <Button variant="primary" size="xs" loading={fixBusy} disabled={!data.can_fix || busy !== null} onClick={() => openNote("fix")}>{tv.sendFix}</Button>
                  </span>
                </Tooltip>
              )}
              {data.can_dismiss && (
                <Button variant="danger-ghost" size="xs" loading={dismissBusy} disabled={busy !== null} onClick={() => openNote("dismiss")}>
                  {!dismissBusy && <ShieldOff className="h-3 w-3" />}{tv.dismiss}
                </Button>
              )}
            </div>
          )}
        </div>
      </Collapsible>

      <Dialog open={noteDialog !== null} onOpenChange={(v) => { if (!v && !dialogBusy) setNoteDialog(null); }}>
        <DialogContent className="z-[60] max-w-md p-5" overlayClassName="z-[60]" aria-label={noteDialog === "dismiss" ? tv.dismissTitle : tv.fixTitle}>
          <DialogTitle className="text-base font-semibold text-stone-900">{dialogTitle}</DialogTitle>
          <p className="mt-1.5 text-xs leading-relaxed text-stone-500">{dialogDesc}</p>
          <NoteField value={note} onChange={setNote} placeholder={tv.notePlaceholder} disabled={dialogBusy} />
          <div className="mt-4 flex justify-end gap-2">
            <Button variant="secondary" size="md" disabled={dialogBusy} onClick={() => setNoteDialog(null)}>{t.common.cancel}</Button>
            {noteDialog === "dismiss"
              ? <Button variant="danger" size="md" loading={dismissBusy} onClick={() => void doDismiss()}>{general ? tv.dismissConfirmGeneral : tv.dismissConfirm}</Button>
              : <Button variant="primary" size="md" loading={fixBusy} onClick={() => void doFix()}>{tv.sendFixConfirm}</Button>}
          </div>
        </DialogContent>
      </Dialog>
      {dialog}
    </div>
  );
}
