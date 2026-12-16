import { AlertCircle, Check, CheckCircle2, CornerDownRight, Cpu, FolderGit2, FolderOpen, GitBranch, Layers, ListChecks, Loader2, Package, PenLine, ShieldCheck, Terminal, Trash2, X, type LucideIcon } from "lucide-react";
import { tr } from "../../i18n";
import type { ActionProposal, Draft, SpawnItem, TaskGroupReviewState, TaskGroupStatus, TaskGroupView } from "../../types";
import { stripMarkdownToPlain } from "../../utils/richText";
import { MarkdownBody } from "../MarkdownBody";
import { CardChip, DecisionCard, StatusPill, type DecisionCardState, type StatusPillTone } from "./DecisionCard";
import { getEffortDisplay } from "./engineDisplay";
import type { AskSteer } from "./useAskZeno";

/** Code-point offset (what the server counts) → UTF-16 index, snapped forward to a line start outside any code fence. */
export function steerCut(text: string, at: number): number {
  let i = 0;
  for (let n = 0; i < text.length && n < at; n++) i += (text.codePointAt(i) ?? 0) > 0xffff ? 2 : 1;
  if (i > 0 && i < text.length && text[i - 1] !== "\n") { const nl = text.indexOf("\n", i); i = nl === -1 ? text.length : nl + 1; }
  const fences = (s: string) => s.split("\n").filter((l) => l.trimStart().startsWith("```")).length;
  if (fences(text.slice(0, i)) % 2 === 1) {
    const close = text.slice(i).search(/^\s*```.*$/m);
    if (close === -1) return text.length;
    const nl = text.indexOf("\n", i + close);
    return nl === -1 ? text.length : nl + 1;
  }
  return i;
}

const plainTitle = (raw: string) => stripMarkdownToPlain(raw) || raw.trim();
const isOwnSessionDir = (p: ActionProposal) =>
  (p.payload.task_session_version ?? 0) >= 1 && p.payload.workspace_kind === "session_dir"
  && p.payload.repo_path.replace(/\/+$/, "").endsWith(`/${p.domain}/${p.id}`);

type ProposalStatusKey =
  | "live_running" | "live_failed" | "live_cancelled" | "live_done"
  | "executed" | "expired" | "rejected" | "failed" | "executing"
  | "auto_queued" | "spawn_queued" | "auto_waiting" | "pending";

const PROPOSAL_BADGE: Record<ProposalStatusKey, { tone: StatusPillTone; icon?: LucideIcon; state: DecisionCardState }> = {
  live_running: { tone: "running", icon: Loader2, state: "done" },
  live_failed: { tone: "danger", icon: AlertCircle, state: "danger" },
  live_cancelled: { tone: "muted", icon: X, state: "muted" },
  live_done: { tone: "success", icon: CheckCircle2, state: "done" },
  executed: { tone: "success", icon: CheckCircle2, state: "done" },
  expired: { tone: "muted", icon: X, state: "muted" },
  rejected: { tone: "muted", icon: X, state: "muted" },
  failed: { tone: "danger", icon: AlertCircle, state: "danger" },
  executing: { tone: "running", icon: Loader2, state: "pending" },
  auto_queued: { tone: "running", icon: Loader2, state: "pending" },
  spawn_queued: { tone: "running", icon: Loader2, state: "pending" },
  auto_waiting: { tone: "pending", state: "pending" },
  pending: { tone: "pending", state: "pending" },
};

function proposalStatusKey(p: ActionProposal): ProposalStatusKey {
  if (p.status === "executed") {
    const st = p.receipt?.session_status?.toLowerCase() ?? "";
    if (st === "completed" || st === "done") return "live_done";
    if (st === "failed" || st === "error") return "live_failed";
    if (st === "cancelled" || st === "canceled" || st === "aborted") return "live_cancelled";
    if (p.session_active) return "live_running";
    return "executed";
  }
  if (p.status === "expired") return "expired";
  if (p.status === "rejected") return "rejected";
  if (p.status === "failed") return "failed";
  if (p.status === "executing") return "executing";
  const isSpawn = p.created_by === "ask_zeno_spawn" || Boolean(p.spawn);
  if (p.auto_state === "queued" && p.waiting_inputs) return "auto_waiting";
  if (p.auto_state === "queued") return isSpawn ? "spawn_queued" : "auto_queued";
  return "pending";
}

export function ShareProposalCard({ proposal: p, domainShort }: { proposal: ActionProposal; domainShort: (id: string) => string | undefined }) {
  const tt = tr(), tc = tt.verify.card, tv = tt.verify.panel, ts = tt.ask.share;
  const key = proposalStatusKey(p);
  const badge = PROPOSAL_BADGE[key];
  const receipt = p.receipt;
  const dom = domainShort(p.domain) ?? p.domain;
  const ownDir = isOwnSessionDir(p);
  const title = plainTitle(receipt?.title || p.payload.title || ts.codingTask);
  const branch = receipt?.branch || (p.payload.use_worktree ? p.payload.branch : null);
  const model = receipt?.model || p.payload.model;
  const effortVal = Object.values(p.payload.model_options ?? {})[0];
  const effort = effortVal ? getEffortDisplay(effortVal) : null;
  const isRejected = p.status === "rejected" || p.status === "expired";
  const summary = receipt?.result_summary?.trim();
  const reason = p.payload.reason?.trim();
  const acceptanceCount = p.payload.acceptance?.length ?? 0;
  const deliveryFiles = receipt?.delivery?.files.length ?? 0;
  const qaLabel = receipt?.verification_state ? (tv.state[receipt.verification_state] ?? receipt.verification_state) : null;

  return (
    <DecisionCard
      state={badge.state} accent="indigo" icon={Terminal} compact title={tc.title}
      chips={dom ? <CardChip>{dom}</CardChip> : undefined}
      status={<StatusPill tone={badge.tone} icon={badge.icon}>{tc.status[key]}</StatusPill>}
    >
      <div className="mt-2.5 space-y-2">
        <div className="text-sm font-semibold leading-snug text-stone-900">{title}</div>
        <div className="flex flex-wrap items-center gap-1.5 text-xs text-stone-600">
          {(ownDir || p.payload.repo_name) && (
            <span className="inline-flex items-center gap-1 rounded-md border border-stone-200 bg-white px-2 py-0.5 font-medium text-stone-700">
              {ownDir ? <><FolderOpen className="h-3 w-3 text-stone-400" />{tc.sessionDir}</> : <><FolderGit2 className="h-3 w-3 text-stone-400" />{p.payload.repo_name}</>}
            </span>
          )}
          {branch && (
            <span className="inline-flex items-center gap-1 rounded-md border border-indigo-200/80 bg-indigo-50/70 px-2 py-0.5 font-mono text-indigo-700">
              <GitBranch className="h-3 w-3" />{branch}
            </span>
          )}
          {model && (
            <span className="inline-flex items-center gap-1.5 rounded-md border border-stone-200 bg-white px-2 py-0.5 font-mono text-stone-600">
              <Cpu className="h-3 w-3 text-stone-400" /><span>{model}</span>
              {effort && (
                <span className="inline-flex items-center gap-1 font-sans text-stone-500">
                  <span className="size-1.5 rounded-full" style={{ backgroundColor: effort.dotColor }} />
                  {effort.label}
                </span>
              )}
            </span>
          )}
        </div>
        {summary && (
          <div className="rounded-lg border border-stone-200/80 bg-white px-3 py-2">
            <MarkdownBody markdown={summary} plain compact className="text-xs leading-relaxed text-stone-700" />
          </div>
        )}
        {!summary && !isRejected && reason && plainTitle(reason) !== title && (
          <p className="text-xs leading-relaxed text-stone-600">{reason}</p>
        )}
        {isRejected && p.reject_reason && (
          <p className="text-xs leading-relaxed text-stone-500">{tc.rejectReason(p.reject_reason)}</p>
        )}
        {(acceptanceCount > 0 || deliveryFiles > 0 || qaLabel) && (
          <div className="flex flex-wrap items-center gap-2 pt-0.5 text-xs text-stone-500">
            {acceptanceCount > 0 && <span className="inline-flex items-center gap-1"><ListChecks className="h-3 w-3 text-stone-400" />{ts.acceptanceCount(acceptanceCount)}</span>}
            {deliveryFiles > 0 && <span className="inline-flex items-center gap-1"><Package className="h-3 w-3 text-stone-400" />{ts.deliveryFiles(deliveryFiles)}</span>}
            {qaLabel && <span className="inline-flex items-center gap-1"><ShieldCheck className="h-3 w-3 text-stone-400" />{ts.qaStatus(qaLabel)}</span>}
          </div>
        )}
      </div>
    </DecisionCard>
  );
}

type GroupChildKey = "pending" | "notStarted" | "running" | "delivered" | "failed" | "rejected" | "startFailed";
function groupChildKey(p: ActionProposal, approved: boolean): GroupChildKey {
  if (p.status === "pending_approval") return approved ? "notStarted" : "pending";
  if (p.status === "rejected" || p.status === "expired") return "rejected";
  if (p.status === "failed") return "startFailed";
  if (p.status !== "executed" || !p.receipt?.harvested_at) return "running";
  const st = p.receipt.session_status;
  return st === "failed" || st === "cancelled" ? "failed" : "delivered";
}
const GROUP_TONE: Record<TaskGroupStatus, StatusPillTone> = {
  pending: "pending", running: "running", partial: "running", summarizing: "running", done: "success", cancelled: "muted",
};
const CHILD_TONE: Record<GroupChildKey, StatusPillTone> = {
  pending: "pending", notStarted: "muted", running: "running", delivered: "success", failed: "danger", rejected: "muted", startFailed: "danger",
};
const REVIEW_TONE: Record<TaskGroupReviewState, StatusPillTone> = {
  approved_pending: "muted", not_approved: "muted", started: "running", start_failed: "danger", finished: "success", skipped: "muted",
};

export function ShareTaskGroupCard({ view, domainShort }: { view: TaskGroupView; domainShort: (id: string) => string | undefined }) {
  const tg = tr().ask.group, ts = tr().ask.share;
  const g = view.group;
  const approved = Boolean(g.approved_at);
  const state: DecisionCardState = g.status === "cancelled" ? "muted" : g.status === "done" ? "done" : "pending";
  const dom = g.domain && g.domain !== "all" ? (domainShort(g.domain) ?? g.domain) : undefined;
  const reviewState = g.review_state ?? "skipped";

  return (
    <DecisionCard
      state={state} accent="indigo" icon={Layers} compact title={tg.title}
      chips={<>{dom && <CardChip>{dom}</CardChip>}<CardChip>{tg.childCount(view.children.length)}</CardChip></>}
      status={<StatusPill tone={GROUP_TONE[g.status]}>{tg.status[g.status]}</StatusPill>}
    >
      <div className="mt-2.5 space-y-2">
        <div className="text-sm font-semibold leading-snug text-stone-900">{plainTitle(g.goal)}</div>
        <ul className="divide-y divide-stone-200/70 rounded-lg border border-stone-200/80 bg-white">
          {view.children.map((c) => {
            const ck = groupChildKey(c, approved);
            const cDom = domainShort(c.domain) ?? c.domain;
            return (
              <li key={c.id} className="flex items-center gap-2 px-3 py-1.5 text-xs">
                <span className="min-w-0 flex-1 truncate font-medium text-stone-800">{plainTitle(c.payload.title)}</span>
                {g.domain === "all" && <CardChip>{cDom}</CardChip>}
                <StatusPill tone={CHILD_TONE[ck]}>{tg.child[ck]}</StatusPill>
              </li>
            );
          })}
          {view.review && (
            <li className="flex items-center gap-2 px-3 py-1.5 text-xs">
              <span className="min-w-0 flex-1 truncate font-medium text-stone-700">{ts.reviewTask} · {plainTitle(view.review.payload.title)}</span>
              <StatusPill tone={REVIEW_TONE[reviewState]}>{tg.review[reviewState]}</StatusPill>
            </li>
          )}
        </ul>
        {g.summary?.trim() && (
          <div className="rounded-lg border border-stone-200/80 bg-white px-3 py-2">
            <MarkdownBody markdown={g.summary.trim()} plain compact className="text-xs leading-relaxed text-stone-700" />
          </div>
        )}
        {g.status === "cancelled" && g.reject_reason && (
          <p className="text-xs leading-relaxed text-stone-500">{tg.rejectReason(g.reject_reason)}</p>
        )}
      </div>
    </DecisionCard>
  );
}

export function ShareSubagentGroup({ spawns, domainShort }: { spawns: SpawnItem[]; domainShort: (id: string) => string | undefined }) {
  const t = tr().ask.subagents;
  if (!spawns.length) return null;
  return (
    <div className="rounded-xl border border-stone-200/90 bg-white">
      <div className="flex items-center gap-2 px-3 py-2 text-xs font-medium text-stone-600">
        <Layers className="h-3.5 w-3.5 shrink-0 text-stone-400" />
        <span>{t.count(spawns.length)}</span>
      </div>
      <ul className="divide-y divide-stone-100 border-t border-stone-100">
        {spawns.map((sp) => (
          <li key={sp.proposal_id} className="flex items-center gap-2 px-3 py-1.5 text-xs">
            <span className="size-1.5 shrink-0 rounded-full bg-stone-400" />
            <span className="min-w-0 flex-1 truncate text-stone-800">{sp.title}</span>
            <CardChip>{domainShort(sp.domain) ?? sp.domain}</CardChip>
            {sp.state && <span className="shrink-0 text-stone-500">{t.state[sp.state]}</span>}
          </li>
        ))}
      </ul>
    </div>
  );
}

export function ShareDraftCard({ draft, domainShort }: { draft: Draft; domainShort: (id: string) => string | undefined }) {
  const ta = tr().ask, td = ta.draft;
  const channel = td.channel[draft.channel] ?? td.channel.other;
  const dom = domainShort(draft.domain) ?? draft.domain;
  const chips = <><CardChip>{channel}</CardChip>{dom && <CardChip>{dom}</CardChip>}</>;
  if (draft.status === "discarded") {
    return (
      <DecisionCard state="muted" accent="amber" icon={PenLine} compact title={td.title} chips={chips} status={<StatusPill tone="muted" icon={Trash2}>{td.discarded}</StatusPill>}>
        <div className="mt-1.5 truncate text-xs text-stone-500">{td.toPrefix(draft.to || td.counterpart)}{draft.text}</div>
      </DecisionCard>
    );
  }
  const copied = draft.status === "copied";
  return (
    <DecisionCard
      state={copied ? "done" : "pending"} accent="amber" icon={PenLine} compact title={td.title} chips={chips}
      status={copied ? <StatusPill tone="success" icon={Check}>{ta.copied}</StatusPill> : <StatusPill tone="pending">{td.needsSend}</StatusPill>}
    >
      <div className="mt-2 space-y-1.5">
        <div className="text-xs text-stone-600"><span className="text-stone-400">{td.recipient}</span><span className="font-medium text-stone-900">{draft.to || td.unspecified}</span></div>
        <div className="whitespace-pre-wrap break-words rounded-lg border border-stone-200/80 bg-white px-3 py-2 text-sm leading-relaxed text-stone-800">{draft.text}</div>
        {draft.intent?.trim() && <div className="text-xs text-stone-500">{td.intent}{draft.intent}</div>}
      </div>
    </DecisionCard>
  );
}

/** Renders assistant Markdown body with any mid-reply inserted user steers drawn in place. */
export function ShareReplyBody({ body, steers }: { body: string; steers?: AskSteer[] }) {
  const ts = tr().ask.steer;
  const delivered = (steers ?? [])
    .filter((s) => s.status === "delivered")
    .map((s) => ({ s, cut: steerCut(body, s.at ?? 0) }))
    .sort((a, b) => a.cut - b.cut);
  if (!delivered.length) return body.trim() ? <MarkdownBody markdown={body} plain className="leading-[1.75] text-stone-800" /> : null;
  const parts: Array<{ text: string; marks: AskSteer[] }> = [];
  let pos = 0;
  for (const { s, cut } of delivered) {
    if (cut > pos || !parts.length) parts.push({ text: body.slice(pos, cut), marks: [] });
    parts[parts.length - 1].marks.push(s);
    pos = Math.max(pos, cut);
  }
  parts.push({ text: body.slice(pos), marks: [] });
  return (
    <div className="min-w-0">
      {parts.map((p, i) => (
        <div key={i}>
          {p.text.trim() && <MarkdownBody markdown={p.text} plain className="leading-[1.75] text-stone-800" />}
          {p.marks.map((s) => (
            <div key={s.key} className="my-2.5 flex justify-end">
              <div className="max-w-[85%] rounded-xl border border-stone-200/80 bg-white px-3 py-1.5">
                <div className="mb-0.5 flex items-center gap-1 text-xs text-stone-400">
                  <CornerDownRight className="h-3 w-3" />{ts.inserted}
                </div>
                <div className="whitespace-pre-wrap break-words text-sm leading-relaxed text-stone-900">{s.text}</div>
              </div>
            </div>
          ))}
        </div>
      ))}
    </div>
  );
}
