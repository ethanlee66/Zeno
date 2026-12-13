import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertCircle, CheckCircle2, ChevronDown, Layers, Loader2, ShieldCheck, X, type LucideIcon } from "lucide-react";
import { approveTaskGroup, fetchTaskGroup, rejectTaskGroup, type SessionApprovePayload } from "../../api";
import { zenoReaction } from "../../configBus";
import { useDomains } from "../../domains";
import { useT } from "../../i18n";
import type { ActionProposal, TaskGroupChildResult, TaskGroupReviewState, TaskGroupStatus, TaskGroupView } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { MarkdownBody } from "../MarkdownBody";
import { SessionApprovalCard, type GroupMemberEdit } from "../SessionApprovalCard";
import { NoteField } from "../VerificationPanel";
import { Badge, Button, Collapsible, Dialog, DialogContent, DialogTitle } from "../ui";
import { CardChip, DecisionCard, StatusPill, type DecisionCardState, type StatusPillTone } from "./DecisionCard";

const POLL_MS = 10_000;
const ACTIVE = new Set(["running", "partial", "summarizing"]);

/** One child's state as the owner reads it after approval (mirrors the backend join's view). */
type ChildKey = "pending" | "notStarted" | "running" | "delivered" | "failed" | "rejected" | "startFailed";
function childKey(p: ActionProposal, approved: boolean): ChildKey {
  if (p.status === "pending_approval") return approved ? "notStarted" : "pending";
  if (p.status === "rejected" || p.status === "expired") return "rejected";
  if (p.status === "failed") return "startFailed";
  if (p.status !== "executed" || !p.receipt?.harvested_at) return "running";
  const st = p.receipt.session_status;
  return st === "failed" || st === "cancelled" ? "failed" : "delivered";
}
const CHILD_TONE: Record<ChildKey, StatusPillTone> = {
  pending: "pending", notStarted: "muted", running: "running", delivered: "success", failed: "danger", rejected: "muted", startFailed: "danger",
};
const GROUP_TONE: Record<TaskGroupStatus, StatusPillTone> = {
  pending: "pending", running: "running", partial: "running", summarizing: "running", done: "success", cancelled: "muted",
};
const GROUP_ICON: Partial<Record<TaskGroupStatus, LucideIcon>> = { running: Loader2, partial: Loader2, summarizing: Loader2, done: CheckCircle2, cancelled: X };
const REVIEW_TONE: Record<TaskGroupReviewState, StatusPillTone> = {
  approved_pending: "muted", not_approved: "muted", started: "running", start_failed: "danger", finished: "success", skipped: "muted",
};

export interface TaskGroupCardProps {
  view: TaskGroupView; domainLabel?: string; compact?: boolean;
  onUpdated?: (next: TaskGroupView) => void; onToast?: ToastFn; onTodoChanged?: () => void;
}

/** Ask Zeno task group: goal, child cards (editable while the group waits), whole-group approve / reject, then
 *  per-child progress and the final summary. */
export function TaskGroupCard({ view: initialView, domainLabel, compact = false, onUpdated, onToast, onTodoChanged }: TaskGroupCardProps) {
  const t = useT(), tg = t.ask.group;
  const domains = useDomains();
  const [view, setView] = useState<TaskGroupView>(initialView);
  const [busy, setBusy] = useState<"approve" | "reject" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [results, setResults] = useState<TaskGroupChildResult[]>(initialView.group.results ?? []);
  const [rejectOpen, setRejectOpen] = useState(false);
  const [reason, setReason] = useState("");
  const [cardsOpen, setCardsOpen] = useState(false);
  useEffect(() => { setView(initialView); setResults(initialView.group.results ?? []); }, [initialView]);

  const g = view.group;
  const allCards = view.review ? [...view.children, view.review] : view.children;
  const pending = g.status === "pending";
  const approved = Boolean(g.approved_at);
  const getters = useRef(new Map<string, () => GroupMemberEdit>());
  const register = useCallback((id: string, get: (() => GroupMemberEdit) | null) => {
    if (get) getters.current.set(id, get); else getters.current.delete(id);
  }, []);
  const adopt = useCallback((next: TaskGroupView) => { setView(next); onUpdated?.(next); }, [onUpdated]);

  // While sessions run (and until the review card ends) the card refreshes itself; the summary appears in place.
  const watching = ACTIVE.has(g.status) || g.review_state === "started";
  useEffect(() => {
    if (!watching) return;
    let cancelled = false;
    const timer = window.setInterval(() => {
      void fetchTaskGroup(g.domain, g.id).then((res) => { if (!cancelled) adopt({ group: res.group, children: res.children, review: res.review }); }).catch(() => {});
    }, POLL_MS);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [watching, g.domain, g.id, adopt]);

  async function approveAll() {
    if (busy) return;
    const expected: Record<string, string> = {}, payloads: Record<string, SessionApprovePayload> = {};
    for (const card of allCards) {
      if (card.status !== "pending_approval") continue;
      const edit = getters.current.get(card.id)?.();
      if (edit && !edit.ok) { setError(tg.fixCard(card.payload.title)); return; }
      expected[card.id] = edit?.ok ? edit.hash : card.content_hash;
      if (edit?.ok) payloads[card.id] = edit.payload;
    }
    setBusy("approve"); setError(null);
    try {
      const res = await approveTaskGroup({ domain: g.domain, gid: g.id, expected_hashes: expected, payloads });
      const results = res.results ?? [];
      if (res.task_group) adopt(res.task_group);
      setResults(results);
      zenoReaction.emit("wink");
      onToast?.(tg.approved(results.filter((r) => r.ok).length, results.length));
      onTodoChanged?.();
    } catch (err) {
      const msg = errMsg(err, tg.approveFailed);
      setError(msg); onToast?.(msg);
    } finally { setBusy(null); }
  }

  async function rejectAll() {
    if (busy) return;
    setBusy("reject"); setError(null);
    try {
      const res = await rejectTaskGroup(g.domain, g.id, reason.trim() || undefined);
      adopt(res.task_group); setRejectOpen(false); onToast?.(tg.rejected);
    } catch (err) {
      const msg = errMsg(err, tg.rejectFailed);
      setError(msg); onToast?.(msg);
    } finally { setBusy(null); }
  }

  const resultOf = useMemo(() => new Map(results.map((r) => [r.id, r])), [results]);
  const state: DecisionCardState = g.status === "cancelled" ? "muted" : g.status === "done" ? "done" : "pending";
  const pillTone = GROUP_TONE[g.status];
  const reviewState = g.review_state ?? "skipped";
  // Cross-domain groups (stored as "all"): every card keeps its own domain, shown per card; the review card may take
  // deliverables of children in other domains, flagged before approval.
  const cardDom = (id: string) => g.card_domains?.[id] ?? g.domain;
  const multi = g.domain === "all";
  const groupLabel = multi ? [...new Set(allCards.map((c) => cardDom(c.id)))].map((d) => domains.shortOf(d)).join(" / ") : domainLabel;
  const childLabel = (id: string) => (multi ? domains.shortOf(cardDom(id)) : undefined);
  const domBadge = (id: string) => multi && <Badge color={domains.colorOf(cardDom(id))} className="text-2xs">{domains.shortOf(cardDom(id))}</Badge>;
  const reviewFrom = view.review ? [...new Set(view.children.map((c) => cardDom(c.id)).filter((d) => d !== cardDom(view.review!.id)))] : [];
  const reviewWarn = reviewFrom.length ? t.verify.card.crossDomainInput(reviewFrom.map((d) => domains.labelOf(d)).join(" / ")) : undefined;
  const member = (held: boolean, badge?: string, warnBadge?: string) => ({ held, register, badge, warnBadge });

  return (
    <DecisionCard
      state={state} accent="indigo" icon={Layers} title={tg.title} compact={compact} active={ACTIVE.has(g.status)}
      chips={<>{groupLabel && <CardChip>{groupLabel}</CardChip>}<CardChip>{tg.childCount(view.children.length)}</CardChip></>}
      status={<StatusPill tone={pillTone} icon={GROUP_ICON[g.status]} spin={pillTone === "running"}>{tg.status[g.status]}</StatusPill>}
    >
      <div className="mt-2.5 space-y-1">
        <div className="text-sm font-semibold leading-snug text-stone-900">{g.goal}</div>
        {pending && <p className="text-xs leading-relaxed text-stone-500">{tg.pendingHint}</p>}
      </div>

      {pending && (
        <div className="mt-3 space-y-2">
          {view.children.map((c) => (
            <SessionApprovalCard key={c.id} proposal={c} compact domainLabel={childLabel(c.id)} groupMember={member(true)} onToast={onToast} onTodoChanged={onTodoChanged}
              onUpdated={(next) => adopt({ ...view, children: view.children.map((x) => (x.id === next.id ? next : x)) })} />
          ))}
          {view.review && (
            <SessionApprovalCard proposal={view.review} compact domainLabel={childLabel(view.review.id)} groupMember={member(true, tg.reviewBadge, reviewWarn)} onToast={onToast}
              onUpdated={(next) => adopt({ ...view, review: next })} />
          )}
        </div>
      )}

      {!pending && (
        <ul className="mt-3 space-y-1 rounded-lg border border-stone-200/80 bg-white/80 px-3 py-2">
          {view.children.map((c, i) => {
            const key = childKey(c, approved);
            const res = resultOf.get(c.id);
            const why = (res && !res.ok && res.error) || (key === "rejected" && c.reject_reason) || (key === "startFailed" && c.last_error) || null;
            return (
              <li key={c.id} className="flex flex-wrap items-center gap-2 py-0.5">
                <span className="w-4 shrink-0 text-right text-xs tabular-nums text-stone-400">{i + 1}</span>
                <span className="min-w-0 flex-1 truncate text-sm text-stone-800" title={c.payload.title}>{c.payload.title}</span>
                {domBadge(c.id)}
                <StatusPill tone={CHILD_TONE[key]} spin={key === "running"} icon={key === "running" ? Loader2 : undefined}>{tg.child[key]}</StatusPill>
                {why && <p className="basis-full pl-6 text-xs leading-relaxed text-stone-500">{why}</p>}
              </li>
            );
          })}
          {view.review && (
            <li className="flex flex-wrap items-center gap-2 border-t border-stone-100 pt-1.5">
              <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-indigo-500" />
              <span className="min-w-0 flex-1 truncate text-sm text-stone-800" title={view.review.payload.title}>{view.review.payload.title}</span>
              {domBadge(view.review.id)}
              {reviewWarn && <Badge tone="warn" className="text-2xs">{reviewWarn}</Badge>}
              <StatusPill tone={REVIEW_TONE[reviewState]} spin={reviewState === "started"} icon={reviewState === "started" ? Loader2 : undefined}>{tg.review[reviewState]}</StatusPill>
              {g.review_error && <p className="basis-full pl-6 text-xs leading-relaxed text-stone-500">{g.review_error}</p>}
            </li>
          )}
        </ul>
      )}

      {g.status === "cancelled" && g.reject_reason && <p className="mt-2 break-words text-xs leading-relaxed text-stone-500">{tg.rejectReason(g.reject_reason)}</p>}

      {g.summary && (
        <div className="mt-3 space-y-1.5 rounded-lg border border-emerald-200/80 bg-white/90 px-3.5 py-3">
          <div className="flex items-center gap-2 text-xs font-medium text-stone-500">
            <span>{tg.summary}</span>
            {g.summary_by === "fallback" && <span className="text-stone-400">· {tg.fallback}</span>}
          </div>
          <MarkdownBody markdown={g.summary} compact className="text-sm leading-relaxed text-stone-800" />
        </div>
      )}
      {g.status === "summarizing" && <p className="mt-2 text-xs text-stone-500">{tg.summarizing}</p>}

      {!pending && (
        <div className="mt-2">
          <button type="button" onClick={() => setCardsOpen((v) => !v)} className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-2 py-1 text-xs font-medium text-stone-500 transition hover:bg-stone-100 hover:text-stone-800">
            <span>{cardsOpen ? tg.hideCards : tg.showCards}</span>
            <ChevronDown className={`h-3 w-3 transition-transform duration-200 ${cardsOpen ? "rotate-180" : ""}`} />
          </button>
          <Collapsible open={cardsOpen}>
            <div className="space-y-2 pt-1.5">
              {allCards.map((c) => (
                <SessionApprovalCard key={c.id} proposal={c} compact domainLabel={childLabel(c.id)} onToast={onToast} onTodoChanged={onTodoChanged}
                  groupMember={c.id === view.review?.id ? member(g.review_state === "approved_pending", tg.reviewBadge, reviewWarn) : undefined} />
              ))}
            </div>
          </Collapsible>
        </div>
      )}

      {error && (
        <div role="alert" className="mt-3 flex items-start gap-2 rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs leading-relaxed text-rose-700">
          <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" /><span>{error}</span>
        </div>
      )}

      {pending && (
        <div className="mt-3 flex flex-wrap items-center justify-end gap-2">
          <Button variant="ghost" size="sm" disabled={busy !== null} onClick={() => { setReason(""); setRejectOpen(true); }} className="text-stone-500 hover:text-stone-800">{tg.rejectAll}</Button>
          <Button variant="primary" size="sm" loading={busy === "approve"} disabled={busy !== null} onClick={() => void approveAll()} className="bg-indigo-600 text-white hover:bg-indigo-700">
            {busy !== "approve" && <Layers className="h-3.5 w-3.5" />}{tg.approveAll(view.children.filter((c) => c.status === "pending_approval").length)}
          </Button>
        </div>
      )}

      <Dialog open={rejectOpen} onOpenChange={(v) => { if (!v && busy !== "reject") setRejectOpen(false); }}>
        <DialogContent className="z-[60] max-w-md p-5" overlayClassName="z-[60]" aria-label={tg.rejectTitle}>
          <DialogTitle className="text-base font-semibold text-stone-900">{tg.rejectTitle}</DialogTitle>
          <p className="mt-1.5 text-xs leading-relaxed text-stone-500">{tg.rejectDesc}</p>
          <NoteField value={reason} onChange={setReason} placeholder={t.verify.card.rejectPlaceholder} disabled={busy === "reject"} />
          <div className="mt-4 flex justify-end gap-2">
            <Button variant="secondary" size="md" disabled={busy === "reject"} onClick={() => setRejectOpen(false)}>{t.verify.card.rejectKeep}</Button>
            <Button variant="danger" size="md" loading={busy === "reject"} onClick={() => void rejectAll()}>{tg.rejectConfirm}</Button>
          </div>
        </DialogContent>
      </Dialog>
    </DecisionCard>
  );
}
