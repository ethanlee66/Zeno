import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  AlertCircle, CheckCircle2, ChevronDown, Cpu, ExternalLink,
  FileSearch, FolderGit2, GitBranch, Loader2, RefreshCw, RotateCcw, SlidersHorizontal, Terminal, X,
} from "lucide-react";
import { ApiError, approveT3Proposal, fetchProposals, fetchT3Models, fetchT3ProposalStatus, openT3App, rejectT3Proposal, runPreDispatch } from "../api";
import { zenoReaction } from "../configBus";
import { useT } from "../i18n";
import type { ActionProposal, DomainRepo, T3ModelsResponse } from "../types";
import { useDomains } from "../domains";
import { errMsg, readJsonStorage, useAllDomainRepos, useCopyFeedback, useDomainRepos, writeJsonStorage } from "../utils/common";
import { stripMarkdownToPlain } from "../utils/richText";
import type { ToastFn } from "../utils/useTodoActions";
import { CardChip, DecisionCard, StatusPill, type DecisionCardState } from "./ask/DecisionCard";
import { getEffortDisplay } from "./ask/engineDisplay";
import { T3ModelPicker, type T3ModelSelection } from "./T3ModelPicker";
import { VerificationPanel } from "./VerificationPanel";
import { DesignReviewSection, isDesignGate, PREDISPATCH_ACTIVE, PreDispatchBlock } from "./CodingLoopSections";
import { Button, Checkbox, Collapsible, CopyIcon, Input, Select, Textarea, Tooltip, type SelectOption } from "./ui";

const T3_MODEL_PREF_KEY = "zeno.t3.modelPref";
let T3_MODELS_CACHE: T3ModelsResponse | null = null;
let T3_MODELS_INFLIGHT: Promise<T3ModelsResponse> | null = null;

function loadT3ModelsCached(): Promise<T3ModelsResponse> {
  if (T3_MODELS_CACHE) return Promise.resolve(T3_MODELS_CACHE);
  if (!T3_MODELS_INFLIGHT) {
    T3_MODELS_INFLIGHT = fetchT3Models().then((r) => (T3_MODELS_CACHE = r)).finally(() => { T3_MODELS_INFLIGHT = null; });
  }
  return T3_MODELS_INFLIGHT;
}

export interface T3ApprovalCardProps {
  proposal: ActionProposal; repos?: DomainRepo[]; onUpdated?: (next: ActionProposal) => void;
  onTodoChanged?: () => void; onToast?: ToastFn; compact?: boolean; showContext?: boolean;
  domainLabel?: string; todoDone?: boolean; onReopenTodo?: () => Promise<void> | void;
}

interface LiveT3Summary { status?: string; isActive: boolean; provider?: string; model?: string; updatedAt?: string; latestText?: string; }
interface T3FormState { repoPath: string; title: string; prompt: string; useWorktree: boolean; baseRef: string; branch: string; openApp: boolean; moveTodo: boolean; designFirst: boolean; }

const CUSTOM_REPO = "__custom_repo__";
const ACTIVE_T3_STATUSES = new Set(["running", "working", "in_progress", "executing", "queued", "pending", "waiting", "starting"]);
const plainTitle = (raw: string) => stripMarkdownToPlain(raw) || raw.trim();
const formFromProposal = (p: ActionProposal): T3FormState => ({
  repoPath: p.payload.repo_path, title: plainTitle(p.payload.title), prompt: p.payload.prompt,
  useWorktree: p.payload.use_worktree, baseRef: p.payload.base_ref ?? "", branch: p.payload.branch ?? "",
  openApp: p.payload.open_app, moveTodo: p.payload.move_todo_to_active, designFirst: p.payload.design_first ?? false,
});

function parseT3Status(raw: Record<string, unknown>): LiveT3Summary {
  const t = (raw.thread && typeof raw.thread === "object" ? raw.thread : raw) as Record<string, unknown>;
  const str = (v: unknown) => (typeof v === "string" ? v : undefined);
  const status = str(t.status);
  const isActive = Boolean(str(t.activeRunId)?.trim()) || t.blockedOnThreadWait === true ||
    (typeof t.pendingRequestCount === "number" && t.pendingRequestCount > 0) ||
    Boolean(status && ACTIVE_T3_STATUSES.has(status.trim().toLowerCase()));
  let latestText: string | undefined;
  const messages = Array.isArray(raw.messages) ? raw.messages : Array.isArray(t.messages) ? t.messages : [];
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i] as Record<string, unknown>;
    if (str(m?.role)?.toLowerCase() === "user") continue;
    const text = str(m?.text) ?? str(m?.content) ?? str(m?.summary) ?? "";
    if (text.trim()) { latestText = text.trim().slice(0, 260); break; }
  }
  return { status, isActive, provider: str(t.providerInstanceId) ?? str(t.provider), model: str(t.model), updatedAt: str(t.updatedAt), latestText };
}

function CheckLabel({ checked, disabled, onChange, label, icon, className = "" }: {
  checked: boolean; disabled?: boolean; onChange: (next: boolean) => void; label: string; icon?: ReactNode; className?: string;
}) {
  return (
    <div className={`flex items-center gap-1.5 ${className}`}>
      <Checkbox checked={checked} disabled={disabled} onCheckedChange={onChange} aria-label={label} />
      <button type="button" disabled={disabled} onClick={() => onChange(!checked)} className="flex cursor-pointer items-center gap-1.5 text-left disabled:cursor-not-allowed disabled:opacity-50">
        {icon}<span>{label}</span>
      </button>
    </div>
  );
}

const STATUS_BADGE_MAP = {
  live_running: { tone: "running", icon: Loader2, spin: true },
  live_failed: { tone: "danger", icon: AlertCircle },
  live_cancelled: { tone: "muted", icon: X },
  live_done: { tone: "success", icon: CheckCircle2 },
  executed: { tone: "success", icon: CheckCircle2 },
  expired: { tone: "muted", icon: X },
  rejected: { tone: "muted", icon: X },
  failed: { tone: "danger", icon: AlertCircle },
  executing: { tone: "running", icon: Loader2, spin: true },
  pending: { tone: "pending" },
} as const;

export function T3ApprovalCard({
  proposal: initialProposal, repos: providedRepos, onUpdated, onTodoChanged, onToast,
  compact = false, showContext = true, domainLabel, todoDone = false, onReopenTodo,
}: T3ApprovalCardProps) {
  const t = useT();
  const tc = t.verify.card;
  const isAuto = initialProposal.created_by === "auto_triage";
  const [proposal, setProposal] = useState<ActionProposal>(initialProposal);
  const { repos: loadedRepos } = useDomainRepos(proposal.domain, providedRepos);
  const domains = useDomains();
  const allRepos = useAllDomainRepos(proposal.status === "pending_approval" || proposal.status === "failed");
  const [customPath, setCustomPath] = useState<string | null>(null);
  const [t3Models, setT3Models] = useState<T3ModelsResponse | null>(() => T3_MODELS_CACHE);
  const [form, setForm] = useState<T3FormState>(() => formFromProposal(initialProposal));
  const [detailsOpen, setDetailsOpen] = useState(false);

  const initialModelSelection = useMemo<T3ModelSelection>(() => {
    const [pProv, pMod] = [initialProposal.payload.provider?.trim() ?? "", initialProposal.payload.model?.trim() ?? ""];
    if (pProv || pMod) {
      const [optionId = "", optionValue = ""] = Object.entries(initialProposal.payload.model_options ?? {})[0] ?? [];
      return { provider: pProv, model: pMod, optionId, optionValue };
    }
    const s = readJsonStorage<Partial<T3ModelSelection> | null>(T3_MODEL_PREF_KEY, null);
    if (s && typeof s.provider === "string" && typeof s.model === "string") {
      return { provider: s.provider, model: s.model, optionId: typeof s.optionId === "string" ? s.optionId : "", optionValue: typeof s.optionValue === "string" ? s.optionValue : "" };
    }
    return { provider: "", model: "", optionId: "", optionValue: "" };
  }, [initialProposal.id, initialProposal.payload.provider, initialProposal.payload.model, initialProposal.payload.model_options]);

  const [modelSelection, setModelSelection] = useState<T3ModelSelection>(initialModelSelection);
  const [busy, setBusy] = useState<"approve" | "reject" | "open" | "status" | "reopen" | "locate" | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(initialProposal.last_error ?? null);
  const [liveStatus, setLiveStatus] = useState<LiveT3Summary | null>(null);
  const copyId = useCopyFeedback(1400);
  const patchForm = useCallback((patch: Partial<T3FormState>) => setForm((f) => ({ ...f, ...patch })), []);

  // Proposals this card pushed up itself (pre-dispatch / design updates): adopt them without wiping unsaved form edits.
  const selfPushed = useRef<ActionProposal | null>(null);
  const adoptProposal = useCallback((next: ActionProposal) => {
    selfPushed.current = next; setProposal(next); onUpdated?.(next);
  }, [onUpdated]);
  useEffect(() => {
    if (initialProposal === selfPushed.current) { setProposal(initialProposal); return; }
    setProposal(initialProposal); setForm(formFromProposal(initialProposal));
    setErrorMsg(initialProposal.last_error ?? null); setModelSelection(initialModelSelection); setCustomPath(null);
  }, [initialProposal, initialModelSelection]);
  useEffect(() => { setLiveStatus(null); setDetailsOpen(false); }, [initialProposal.id]);
  useEffect(() => {
    let cancelled = false;
    void loadT3ModelsCached().then((res) => { if (!cancelled) setT3Models(res); }).catch(() => {});
    return () => { cancelled = true; };
  }, []);

  // Own domain's repos first, then other domains' (cards may target any local repo/dir; approval is the gate).
  const selectableRepos = useMemo(() => {
    const seen = new Set<string>();
    const entries: { repo: DomainRepo; domain: string }[] = [];
    const push = (domain: string, list: DomainRepo[]) => {
      for (const r of list) if (r.exists && !seen.has(r.path)) { seen.add(r.path); entries.push({ repo: r, domain }); }
    };
    push(proposal.domain, loadedRepos);
    for (const [d, list] of Object.entries(allRepos)) if (d !== proposal.domain) push(d, list);
    if (seen.has(proposal.payload.repo_path)) return entries;
    const own: DomainRepo = { name: proposal.payload.repo_name, path: proposal.payload.repo_path, exists: true, is_git: proposal.payload.use_worktree, default_branch: proposal.payload.base_ref, keywords: [], source: "proposal" };
    return [{ repo: own, domain: proposal.domain }, ...entries];
  }, [loadedRepos, allRepos, proposal.domain, proposal.payload.base_ref, proposal.payload.repo_name, proposal.payload.repo_path, proposal.payload.use_worktree]);

  const selectedRepo = customPath !== null ? undefined : (selectableRepos.find((e) => e.repo.path === form.repoPath) ?? selectableRepos[0])?.repo;
  const repoOptions = useMemo<SelectOption[]>(() => [
    ...selectableRepos.map(({ repo, domain }) => ({ value: repo.path, label: repo.name, description: domain === proposal.domain ? repo.path : `${domains.labelOf(domain)} · ${repo.path}` })),
    { value: CUSTOM_REPO, label: tc.customPath, description: tc.customPathDesc },
  ], [selectableRepos, proposal.domain, domains, tc]);

  const editable = proposal.status === "pending_approval" || proposal.status === "failed";
  const isExecuted = proposal.status === "executed";
  const isRejected = proposal.status === "rejected" || proposal.status === "expired";
  const activeProv = (t3Models?.providers ?? []).find((p) => p.id === modelSelection.provider);
  const activeOptDesc = activeProv?.models.find((m) => m.id === modelSelection.model)?.option ?? activeProv?.models.find((m) => m.option)?.option ?? null;

  function handleRepoChange(nextPath: string) {
    // A new target never inherits the previous repo's base ref; worktree follows whether it is git.
    if (nextPath === CUSTOM_REPO) { setCustomPath(""); patchForm({ repoPath: "", baseRef: "", useWorktree: true }); return; }
    setCustomPath(null);
    const m = selectableRepos.find((e) => e.repo.path === nextPath)?.repo;
    patchForm({ repoPath: nextPath, baseRef: m?.default_branch ?? "", useWorktree: m?.is_git ?? true });
  }

  async function handleApprove() {
    if (busy) return;
    const [cleanTitle, cleanPrompt] = [form.title.trim(), form.prompt.trim()];
    if (!cleanTitle || !cleanPrompt) { setDetailsOpen(true); setErrorMsg(tc.needTitlePrompt); return; }
    if (!form.repoPath.trim()) { setErrorMsg(tc.needPath); return; }
    const [cleanProvider, cleanModel] = [modelSelection.provider.trim(), modelSelection.model.trim()];
    if (cleanProvider && !cleanModel) { setErrorMsg(tc.needModel); return; }
    const optId = modelSelection.optionId.trim() || activeOptDesc?.id || "";
    const optVal = modelSelection.optionValue.trim();

    setBusy("approve"); setErrorMsg(null);
    try {
      const res = await approveT3Proposal({
        domain: proposal.domain, id: proposal.id, expected_hash: proposal.content_hash,
        payload: {
          repo_path: form.repoPath.trim(), repo_name: customPath !== null ? undefined : selectedRepo?.name ?? proposal.payload.repo_name,
          title: cleanTitle, prompt: cleanPrompt, use_worktree: form.useWorktree,
          base_ref: form.useWorktree ? form.baseRef.trim() || undefined : undefined,
          branch: form.useWorktree ? form.branch.trim() || undefined : undefined,
          provider: cleanProvider, model: cleanModel,
          model_options: cleanProvider && cleanModel && optId && optVal ? { [optId]: optVal } : {},
          open_app: form.openApp, move_todo_to_active: form.moveTodo, design_first: form.designFirst,
          ...(proposal.payload.context_files ? { context_files: proposal.payload.context_files } : {}),
        },
      });
      writeJsonStorage(T3_MODEL_PREF_KEY, { provider: cleanProvider, model: cleanModel, optionId: optId || undefined, optionValue: optVal || undefined });
      if (res.proposal) { setProposal(res.proposal); onUpdated?.(res.proposal); }
      if (res.todo_moved) onTodoChanged?.();
      zenoReaction.emit("wink");
      onToast?.(tc.created(Boolean(res.todo_moved)));
    } catch (err) {
      const body = (err instanceof ApiError ? err.data : null) as { proposal?: ActionProposal } | null;
      if (body?.proposal) { setProposal(body.proposal); onUpdated?.(body.proposal); }
      const msg = errMsg(err, tc.createFailed);
      setErrorMsg(msg); onToast?.(msg);
    } finally { setBusy(null); }
  }

  async function runAction(kind: "reject" | "open", fn: () => Promise<void>, fallback: string, setErr = false) {
    if (busy) return;
    setBusy(kind);
    if (setErr) setErrorMsg(null);
    try { await fn(); }
    catch (err) { const msg = errMsg(err, fallback); if (setErr) setErrorMsg(msg); onToast?.(msg); }
    finally { setBusy(null); }
  }

  const pollLiveStatus = useCallback(async (silent: boolean, notifyUpdate = true, isCancelled?: () => boolean) => {
    if (!silent) { setBusy("status"); setErrorMsg(null); }
    try {
      const res = await fetchT3ProposalStatus(proposal.domain, proposal.id);
      if (isCancelled?.()) return;
      setLiveStatus(parseT3Status(res.t3 ?? {}));
      if (res.proposal) {
        setProposal((prev) => {
          const [a, b] = [prev.receipt, res.proposal.receipt];
          const changed = a?.link !== b?.link || a?.model !== b?.model || a?.provider !== b?.provider || a?.design_phase !== b?.design_phase || a?.design_warning !== b?.design_warning;
          if (changed) { if (notifyUpdate) onUpdated?.(res.proposal); return res.proposal; }
          return prev;
        });
      }
    } catch (err) {
      if (!silent && !isCancelled?.()) { const msg = errMsg(err, tc.progressFailed); setErrorMsg(msg); onToast?.(msg); }
    } finally { if (!silent) setBusy(null); }
  }, [proposal.domain, proposal.id, onToast, onUpdated, tc]);

  const executedThreadId = isExecuted ? proposal.receipt?.thread_id ?? null : null;
  useEffect(() => {
    if (!executedThreadId) return;
    let cancelled = false;
    void pollLiveStatus(true, false, () => cancelled);
    return () => { cancelled = true; };
  }, [executedThreadId, pollLiveStatus]);

  useEffect(() => {
    if (!executedThreadId || !liveStatus?.isActive) return;
    const timer = window.setInterval(() => void pollLiveStatus(true), 8000);
    return () => window.clearInterval(timer);
  }, [executedThreadId, liveStatus?.isActive, pollLiveStatus]);

  // Pre-dispatch (locate first): runs in the background; re-fetch the card every 3 s while queued/running.
  const pdStatus = proposal.predispatch?.status ?? null;
  const pdActive = editable && !!pdStatus && PREDISPATCH_ACTIVE.has(pdStatus);
  const refetchProposal = useCallback(async () => {
    const res = await fetchProposals(proposal.todo_id ? { domain: proposal.domain, todoId: proposal.todo_id } : { domain: proposal.domain });
    return res.proposals.find((p) => p.id === proposal.id) ?? null;
  }, [proposal.domain, proposal.id, proposal.todo_id]);
  useEffect(() => {
    if (!pdActive) return;
    let cancelled = false;
    const timer = window.setInterval(() => {
      void refetchProposal().then((next) => { if (!cancelled && next) adoptProposal(next); }).catch(() => {});
    }, 3000);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [pdActive, refetchProposal, adoptProposal]);

  async function handleLocate() {
    if (busy) return;
    setBusy("locate"); setErrorMsg(null);
    try { const res = await runPreDispatch(proposal.domain, proposal.id); adoptProposal(res.proposal); }
    catch (err) { const msg = errMsg(err, tc.locateFailed); setErrorMsg(msg); onToast?.(msg); }
    finally { setBusy(null); }
  }
  const refreshStatusSilently = useCallback(() => { void pollLiveStatus(true); }, [pollLiveStatus]);
  const designPhase = isExecuted ? proposal.receipt?.design_phase ?? null : null;

  const isLiveRunning = isExecuted && Boolean(liveStatus?.isActive);
  const liveKey = liveStatus?.status?.toLowerCase() ?? "";
  const isLiveFailed = isExecuted && !isLiveRunning && (liveKey === "failed" || liveKey === "error");
  const isLiveDone = isExecuted && !isLiveRunning && (liveKey === "completed" || liveKey === "done");
  const isLiveCancelled = isExecuted && !isLiveRunning && (liveKey === "cancelled" || liveKey === "canceled" || liveKey === "aborted");

  const statusKey: keyof typeof STATUS_BADGE_MAP = isExecuted
    ? isLiveRunning ? "live_running" : isLiveFailed ? "live_failed" : isLiveCancelled ? "live_cancelled" : isLiveDone ? "live_done" : "executed"
    : proposal.status === "expired" ? "expired" : isRejected ? "rejected" : proposal.status === "failed" ? "failed" : proposal.status === "executing" ? "executing" : "pending";
  const badgeCfg = STATUS_BADGE_MAP[statusKey];
  const cardState: DecisionCardState = isExecuted ? (isLiveFailed ? "danger" : isLiveCancelled ? "muted" : "done") : isRejected ? "muted" : proposal.status === "failed" ? "danger" : "pending";

  const receipt = proposal.receipt;
  const displayTitle = plainTitle(form.title || proposal.payload.title);
  const displayReason = proposal.payload.reason?.trim() ?? "";
  const receiptModel = liveStatus?.model || receipt?.model || proposal.payload.model;
  const receiptEffortVal = Object.values(proposal.payload.model_options ?? {})[0];
  const receiptEffort = receiptEffortVal ? getEffortDisplay(receiptEffortVal) : null;

  return (
    <DecisionCard
      state={cardState} accent="indigo" icon={Terminal} title={tc.title} compact={compact} active={isLiveRunning || proposal.status === "executing"}
      chips={domainLabel || isAuto ? (<>{domainLabel && <CardChip>{domainLabel}</CardChip>}{isAuto && <CardChip className="border-violet-200 bg-violet-50 text-violet-700">{tc.autoDrafted}</CardChip>}</>) : undefined}
      status={<StatusPill tone={badgeCfg.tone} icon={"icon" in badgeCfg ? badgeCfg.icon : undefined} spin={"spin" in badgeCfg ? badgeCfg.spin : undefined}>{tc.status[statusKey]}</StatusPill>}
    >
      {showContext && !isRejected && !isExecuted && (displayTitle || displayReason) && (
        <div className="mt-2.5 space-y-1">
          {displayTitle && <div className="text-sm font-semibold leading-snug text-stone-900">{displayTitle}</div>}
          {displayReason && plainTitle(displayReason) !== displayTitle && <p className="text-xs leading-relaxed text-stone-500">{displayReason}</p>}
        </div>
      )}

      {editable && (
        <div className="mt-3 space-y-2.5">
          {todoDone && (
            <div className="flex items-start gap-2 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2 text-xs leading-relaxed text-amber-900">
              <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" />
              <span>{tc.todoDoneWarn(form.moveTodo)}</span>
            </div>
          )}

          <div className={`grid grid-cols-1 gap-2.5 ${compact ? "" : "sm:grid-cols-[minmax(0,1fr)_minmax(0,1.8fr)]"}`}>
            <div className="min-w-0 space-y-1" title={selectedRepo?.path}>
              <label className="flex items-center gap-1.5 text-xs font-medium text-stone-500"><FolderGit2 className="h-3.5 w-3.5 text-stone-400" />{tc.repo}</label>
              <Select value={customPath !== null ? CUSTOM_REPO : form.repoPath} onValueChange={handleRepoChange} options={repoOptions} size="md" disabled={busy !== null} aria-label={tc.repoAria} triggerClassName="h-9 w-full px-3 text-sm font-medium text-stone-800" contentClassName="max-w-[min(520px,calc(100vw-2rem))]" />
              {customPath !== null && (
                <Input size="sm" type="text" value={customPath} disabled={busy !== null} autoFocus placeholder="/Users/you/code/project" aria-label={tc.customPathAria}
                  onChange={(e) => { setCustomPath(e.target.value); patchForm({ repoPath: e.target.value }); }} className="bg-stone-50/70 font-mono text-xs focus:bg-white" />
              )}
            </div>
            <div className="min-w-0 space-y-1">
              <label className="flex items-center gap-1.5 text-xs font-medium text-stone-500"><Cpu className="h-3.5 w-3.5 text-stone-400" />{tc.model}</label>
              <T3ModelPicker t3Models={t3Models} value={modelSelection} onChange={setModelSelection} disabled={busy !== null} />
            </div>
          </div>

          <Collapsible open={detailsOpen}>
            <div className="space-y-3 rounded-lg border border-stone-200/80 bg-white/80 p-3">
              <div className="space-y-1">
                <label className="text-xs font-medium text-stone-500">{tc.sessionTitle}</label>
                <Input size="sm" type="text" value={form.title} disabled={busy !== null} onChange={(e) => patchForm({ title: e.target.value })} />
              </div>
              <div className="space-y-2">
                <CheckLabel checked={form.useWorktree} disabled={busy !== null || selectedRepo?.is_git === false} onChange={(useWorktree) => patchForm({ useWorktree })} label={tc.worktree} icon={<GitBranch className="h-3.5 w-3.5 shrink-0 text-indigo-600" />} className="gap-2 text-xs font-medium text-stone-700" />
                <Collapsible open={form.useWorktree}>
                  <div className="grid grid-cols-1 gap-2 pt-0.5 sm:grid-cols-2">
                    <div className="space-y-0.5"><span className="text-2xs font-medium text-stone-400">{tc.baseRef}</span><Input size="sm" type="text" value={form.baseRef} disabled={busy !== null} onChange={(e) => patchForm({ baseRef: e.target.value })} placeholder="origin/main" className="bg-stone-50/70 font-mono text-xs focus:bg-white" /></div>
                    <div className="space-y-0.5"><span className="text-2xs font-medium text-stone-400">{tc.branch}</span><Input size="sm" type="text" value={form.branch} disabled={busy !== null} onChange={(e) => patchForm({ branch: e.target.value })} placeholder="zeno/fix-task" className="bg-stone-50/70 font-mono text-xs focus:bg-white" /></div>
                  </div>
                </Collapsible>
              </div>
              <div className="space-y-1">
                <label className="text-xs font-medium text-stone-500">{tc.prompt}</label>
                <Textarea value={form.prompt} disabled={busy !== null} onChange={(e) => patchForm({ prompt: e.target.value })} rows={8} className="resize-y p-2.5 text-xs leading-relaxed text-stone-800" />
              </div>
              <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 pt-0.5 text-xs text-stone-600">
                <CheckLabel checked={form.openApp} disabled={busy !== null} onChange={(openApp) => patchForm({ openApp })} label={tc.openApp} />
                <CheckLabel checked={form.designFirst} disabled={busy !== null} onChange={(designFirst) => patchForm({ designFirst })} label={tc.designFirst} />
                {proposal.todo_id && <CheckLabel checked={form.moveTodo} disabled={busy !== null} onChange={(moveTodo) => patchForm({ moveTodo })} label={tc.moveTodo} />}
              </div>
            </div>
          </Collapsible>

          <PreDispatchBlock proposal={proposal} formRepoPath={form.repoPath} onProposal={adoptProposal} onToast={onToast} />

          {errorMsg && <div className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs leading-relaxed text-rose-700">{errorMsg}</div>}

          <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
            <button type="button" onClick={() => setDetailsOpen((v) => !v)} className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-2 py-1 text-xs font-medium text-stone-500 transition hover:bg-stone-100 hover:text-stone-800">
              <SlidersHorizontal className="h-3.5 w-3.5 text-stone-400" />
              <span>{detailsOpen ? tc.collapseOptions : tc.options}</span>
              <ChevronDown className={`h-3 w-3 transition-transform duration-200 ${detailsOpen ? "rotate-180" : ""}`} />
            </button>
            <div className="ml-auto flex flex-wrap items-center gap-2">
              <Tooltip content={tc.locateTip}>
                <span className="inline-flex">
                  <Button variant="secondary" size="sm" loading={busy === "locate"} disabled={busy !== null || pdActive} onClick={() => void handleLocate()}>
                    {busy !== "locate" && <FileSearch className="h-3.5 w-3.5" />}{pdActive ? tc.locating : proposal.predispatch ? tc.relocate : tc.locate}
                  </Button>
                </span>
              </Tooltip>
              <Button variant="ghost" size="sm" disabled={busy !== null} onClick={() => void runAction("reject", async () => { const res = await rejectT3Proposal(proposal.domain, proposal.id); setProposal(res.proposal); onUpdated?.(res.proposal); onToast?.(tc.cancelled); }, tc.cancelFailed, true)} className="text-stone-500 hover:text-stone-800">
                {busy === "reject" && <Loader2 className="h-3.5 w-3.5 animate-spin" />}{t.common.cancel}
              </Button>
              <Button variant="primary" size="sm" disabled={busy !== null || pdActive} onClick={() => void handleApprove()} className="bg-indigo-600 text-white hover:bg-indigo-700">
                {busy === "approve" ? <><Loader2 className="h-3.5 w-3.5 animate-spin" />{tc.creating}</> : <><Terminal className="h-3.5 w-3.5" />{proposal.status === "failed" ? tc.retry : form.designFirst ? tc.approveDesign : tc.approveCreate}</>}
              </Button>
            </div>
          </div>
        </div>
      )}

      {isExecuted && receipt && (
        <div className="mt-2.5 space-y-2.5">
          {showContext && <div className="text-sm font-semibold leading-snug text-stone-900">{plainTitle(receipt.title)}</div>}
          <div className="flex flex-wrap items-center gap-1.5 text-xs text-stone-600">
            <span className="inline-flex items-center gap-1 rounded-md border border-stone-200 bg-white px-2 py-0.5 font-medium text-stone-700"><FolderGit2 className="h-3 w-3 text-stone-400" />{proposal.payload.repo_name}</span>
            {receipt.branch && <span className="inline-flex items-center gap-1 rounded-md border border-indigo-200/80 bg-indigo-50/70 px-2 py-0.5 font-mono text-indigo-700"><GitBranch className="h-3 w-3" />{receipt.branch}</span>}
            {receiptModel && (
              <span className="inline-flex items-center gap-1.5 rounded-md border border-stone-200 bg-white px-2 py-0.5 font-mono text-stone-600">
                <Cpu className="h-3 w-3 text-stone-400" /><span>{receiptModel}</span>
                {receiptEffort && (
                  <span className="inline-flex items-center gap-1 font-sans text-stone-500">
                    <span className="size-1.5 rounded-full" style={{ backgroundColor: receiptEffort.dotColor, boxShadow: `0 0 5px ${receiptEffort.glowColor}` }} />
                    {receiptEffort.label}
                  </span>
                )}
              </span>
            )}
            <Tooltip content={tc.copyThread}><button type="button" onClick={() => copyId.copy(receipt.thread_id)} aria-label={tc.copyThread} className="inline-flex items-center gap-1 rounded-md border border-stone-200 bg-stone-50 px-2 py-0.5 font-mono text-xs text-stone-600 transition hover:bg-stone-100">
              <span>{receipt.thread_id.slice(0, 12)}…</span>
              <CopyIcon copied={copyId.copied} className="h-3 w-3" />
            </button></Tooltip>
            {receipt.todo_moved && <span className="rounded-md bg-emerald-100/70 px-2 py-0.5 text-xs font-medium leading-4 text-emerald-800">{tc.movedActive}</span>}
          </div>

          {isLiveRunning && todoDone && (
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2 text-xs text-amber-900">
              <div className="flex items-center gap-1.5"><AlertCircle className="h-3.5 w-3.5 shrink-0 text-amber-600" /><span>{tc.runningButDone}</span></div>
              {onReopenTodo && (
                <Button variant="secondary" size="xs" disabled={busy !== null} onClick={async () => { setBusy("reopen"); try { await onReopenTodo(); } finally { setBusy(null); } }} className="border-amber-300 bg-white text-amber-900 hover:bg-amber-50">
                  {busy === "reopen" ? <Loader2 className="h-3 w-3 animate-spin" /> : <RotateCcw className="h-3 w-3" />}{tc.reopen}
                </Button>
              )}
            </div>
          )}

          {liveStatus && (liveStatus.latestText || liveStatus.isActive) && (
            <div className="rounded-lg border border-stone-200/80 bg-white px-3 py-2 text-xs text-stone-600">
              {liveStatus.latestText ? <p className="line-clamp-3 leading-relaxed">{liveStatus.latestText}</p> : <p className="text-stone-400">{tc.agentWorking}</p>}
            </div>
          )}

          {errorMsg && <div className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700">{errorMsg}</div>}

          <div className="flex flex-wrap items-center gap-2 pt-0.5">
            <Button variant="secondary" size="xs" disabled={busy !== null} onClick={() => void runAction("open", async () => { await openT3App(proposal.domain, proposal.id); onToast?.(tc.opened); }, tc.openFailed)}>
              {busy === "open" ? <Loader2 className="h-3 w-3 animate-spin" /> : <Terminal className="h-3 w-3" />}{tc.openInT3}
            </Button>
            {receipt.link && <a href={receipt.link} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 rounded-lg border border-stone-200 bg-white px-2.5 py-1 text-xs font-medium text-stone-700 transition hover:bg-stone-50">{tc.openLink}<ExternalLink className="h-3 w-3 text-stone-400" /></a>}
            <Button variant="ghost" size="xs" disabled={busy !== null} onClick={() => !busy && void pollLiveStatus(false)} className="text-stone-500 hover:text-stone-900">
              <RefreshCw className={`h-3 w-3 ${busy === "status" ? "animate-spin" : ""}`} />{tc.refresh}
            </Button>
          </div>

          {isDesignGate(designPhase) && <DesignReviewSection proposal={proposal} onProposal={adoptProposal} onStale={refreshStatusSilently} onToast={onToast} />}

          {proposal.kind === "t3_coding_session" && <VerificationPanel proposal={proposal} onToast={onToast} runBlockedReason={isDesignGate(designPhase) ? tc.designBlocksRun : null} />}
        </div>
      )}

      {isRejected && <div className="mt-2 truncate text-xs text-stone-500">{showContext ? `${plainTitle(proposal.payload.title)} · ` : ""}{proposal.payload.repo_name}</div>}
    </DecisionCard>
  );
}
