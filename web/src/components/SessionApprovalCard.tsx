import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  AlertCircle, CheckCircle2, ChevronDown, Cpu, ExternalLink,
  FileSearch, FolderGit2, FolderOpen, GitBranch, Loader2, OctagonX, RefreshCw, RotateCcw, SlidersHorizontal, Terminal, X,
} from "lucide-react";
import { ApiError, approveSessionProposal, fetchProposals, type SessionApprovePayload, type TaskInputParam, fetchSessionProposalStatus, openSessionExternal, rejectSessionProposal, runPreDispatch, stopAutoCard } from "../api";
import { zenoReaction } from "../configBus";
import { useT } from "../i18n";
import type { ActionProposal, DomainRepo, ModelSource, RunnerModelsResponse, TaskInputRef, TaskType } from "../types";
import { useDomains } from "../domains";
import { errMsg, readJsonStorage, useAllDomainRepos, useCopyFeedback, useDomainRepos, writeJsonStorage } from "../utils/common";
import { stripMarkdownToPlain } from "../utils/richText";
import type { ToastFn } from "../utils/useTodoActions";
import { CardChip, DecisionCard, StatusPill, type DecisionCardState } from "./ask/DecisionCard";
import { getEffortDisplay } from "./ask/engineDisplay";
import { cachedRunnerModels, EMPTY_RUNNER_SELECTION, loadRunnerModelsCached, RunnerModelPicker, toRunnerSelection, type RunnerModelSelection } from "./RunnerModelPicker";
import { NoteField, VerificationPanel } from "./VerificationPanel";
import { DesignReviewSection, isDesignGate, PREDISPATCH_ACTIVE, PreDispatchBlock } from "./CodingLoopSections";
import { AcceptanceEditor, AcceptanceList, cleanAcceptance, InputList, InputsEditor, isThirdParty, mentionsSourceFiles, TaskDeliveryPanel } from "./TaskSessionSections";
import { Button, Checkbox, Collapsible, CopyIcon, Dialog, DialogContent, DialogTitle, Input, Select, Textarea, Tooltip, type SelectOption } from "./ui";

const RUNNER_MODEL_PREF_KEY = "zeno.runner.modelPref";

export interface SessionApprovalCardProps {
  proposal: ActionProposal; repos?: DomainRepo[]; onUpdated?: (next: ActionProposal) => void;
  onTodoChanged?: () => void; onToast?: ToastFn; compact?: boolean; showContext?: boolean;
  domainLabel?: string; todoDone?: boolean; onReopenTodo?: () => Promise<void> | void;
  /** Linked todo / source text; `[文件]` there shows the "attachments must be added by hand" note. */
  sourceText?: string;
  /** Card of a task group that waits for the group decision: collapsed until "edit", no own approve button; the
   *  group card reads the current edits through `register` when the owner approves the whole group. */
  groupMember?: GroupMemberProps;
}
/** The approve body this card would send, or why it cannot be approved yet. */
export type GroupMemberEdit = { ok: true; hash: string; payload: SessionApprovePayload } | { ok: false; error: string };
export interface GroupMemberProps {
  /** The card waits for the group (group still pending, or the review card, which only the group starts). */
  held: boolean;
  register: (id: string, get: (() => GroupMemberEdit) | null) => void;
  /** Shown as a chip (e.g. "independent review · starts after the summary"). */
  badge?: string;
  /** Second chip, highlighted (e.g. the review card of a cross-domain group takes other domains' deliverables). */
  warnBadge?: string;
}

interface LiveSessionSummary { status?: string; isActive: boolean; provider?: string; model?: string; updatedAt?: string; latestText?: string; }
interface SessionFormState {
  repoPath: string; title: string; prompt: string; useWorktree: boolean; baseRef: string; branch: string; openApp: boolean; moveTodo: boolean; designFirst: boolean;
  /** Task sessions: run in the card's own session folder instead of a repo / directory. */
  session: boolean; acceptance: string[]; inputs: TaskInputRef[];
  /** Owner's picks for ambiguous source attachments: note key → attachment id. */
  picks: Record<string, string>;
}

const CUSTOM_REPO = "__custom_repo__";
const SESSION_DIR_OPTION = "__session_dir__";
const isTaskSession = (p: ActionProposal) => (p.payload.task_session_version ?? 0) >= 1;
/** The card's own `<state>/session-workspaces/<domain>/<id>` folder (a custom non-git directory is also `session_dir`, but not this). */
const isOwnSessionDir = (p: ActionProposal) =>
  isTaskSession(p) && p.payload.workspace_kind === "session_dir" && p.payload.repo_path.replace(/\/+$/, "").endsWith(`/${p.domain}/${p.id}`);
const ACTIVE_SESSION_STATUSES = new Set(["running", "working", "in_progress", "executing", "queued", "pending", "waiting", "starting"]);
const plainTitle = (raw: string) => stripMarkdownToPlain(raw) || raw.trim();
/** Default models (design task-sessions.md §16): a session folder is a non-code task, anything else a code task. */
const typeOfKind = (kind: string | undefined): TaskType => (kind === "session_dir" ? "general" : "code");
/** `verify.card.modelSource` key of one of Zeno's defaults (none for an explicit pick or the runner's default, which is already
 *  the picker's own chip). */
const sourceKey = (source: ModelSource | undefined, type: TaskType) => {
  if (source === "type_default") return `type_default_${type}`;
  return source === "global_default" ? source : null;
};
const formFromProposal = (p: ActionProposal): SessionFormState => ({
  repoPath: p.payload.repo_path, title: plainTitle(p.payload.title), prompt: p.payload.prompt,
  useWorktree: p.payload.use_worktree, baseRef: p.payload.base_ref ?? "", branch: p.payload.branch ?? "",
  openApp: p.payload.open_app, moveTodo: p.payload.move_todo_to_active, designFirst: p.payload.design_first ?? false,
  session: isOwnSessionDir(p), acceptance: p.payload.acceptance ?? [], inputs: p.payload.inputs ?? [], picks: {},
});
/** Workspace picker value: the session-folder option, the custom-path option, or the selected repo. */
const workspaceValue = (session: boolean, customPath: string | null, repoPath: string) => {
  if (session) return SESSION_DIR_OPTION;
  return customPath !== null ? CUSTOM_REPO : repoPath;
};
const inputParam = (i: TaskInputRef): TaskInputParam => {
  if (i.kind === "group_deliverable") return { kind: "group_deliverable", group: i.group ?? "", proposal: i.proposal ?? "", index: i.index ?? 0 };
  if (i.kind === "source_attachment") return { kind: "source_attachment", source_id: i.source_id ?? "", attachment_id: i.attachment_id ?? "" };
  return i.kind === "chat_attachment" ? { session: i.session ?? "", id: i.id ?? "" } : { path: i.path ?? "" };
};

function parseSessionStatus(raw: Record<string, unknown>): LiveSessionSummary {
  const str = (v: unknown) => (typeof v === "string" ? v : undefined);
  const status = str(raw.state) ?? str(raw.status);
  const isActive = Boolean(status && ACTIVE_SESSION_STATUSES.has(status.trim().toLowerCase()));
  let latestText: string | undefined;
  const messages = Array.isArray(raw.messages) ? raw.messages : [];
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i] as Record<string, unknown>;
    if (str(m?.role)?.toLowerCase() === "user") continue;
    const text = str(m?.text) ?? str(m?.content) ?? str(m?.summary) ?? "";
    if (text.trim()) { latestText = text.trim().slice(0, 260); break; }
  }
  return { status, isActive, provider: str(raw.provider), model: str(raw.model), updatedAt: str(raw.updated_at), latestText };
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

export function SessionApprovalCard({
  proposal: initialProposal, repos: providedRepos, onUpdated, onTodoChanged, onToast,
  compact = false, showContext = true, domainLabel, todoDone = false, onReopenTodo, sourceText, groupMember,
}: SessionApprovalCardProps) {
  const t = useT();
  const tc = t.verify.card;
  const isAuto = initialProposal.created_by === "auto_triage";
  const [proposal, setProposal] = useState<ActionProposal>(initialProposal);
  const { repos: loadedRepos } = useDomainRepos(proposal.domain, providedRepos);
  const domains = useDomains();
  // All-view cards drafted without a domain show where Zeno filed them (reason in the tooltip).
  const inferredLabel = proposal.inferred_domain ? tc.inferredDomain(domainLabel || domains.labelOf(proposal.domain)) : null;
  const allRepos = useAllDomainRepos(proposal.status === "pending_approval" || proposal.status === "failed");
  const [customPath, setCustomPath] = useState<string | null>(null);
  const [runnerModels, setRunnerModels] = useState<RunnerModelsResponse | null>(() => cachedRunnerModels());
  const [form, setForm] = useState<SessionFormState>(() => formFromProposal(initialProposal));
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [groupExpanded, setGroupExpanded] = useState(false);

  // `touched`: the owner's own pick (or the remembered one pre-filled on a card without a model) — sent on approval and
  // stored as `explicit`. An untouched card sends no model, so the server keeps or re-resolves the card's default.
  const initialModel = useMemo<{ sel: RunnerModelSelection; touched: boolean }>(() => {
    const [pProv, pMod] = [initialProposal.payload.provider?.trim() ?? "", initialProposal.payload.model?.trim() ?? ""];
    if (pProv || pMod) return { sel: toRunnerSelection(pProv, pMod, initialProposal.payload.model_options), touched: false };
    const s = readJsonStorage<Partial<RunnerModelSelection> | null>(RUNNER_MODEL_PREF_KEY, null);
    if (s && typeof s.provider === "string" && typeof s.model === "string" && (s.provider || s.model)) {
      return { sel: { provider: s.provider, model: s.model, optionId: typeof s.optionId === "string" ? s.optionId : "", optionValue: typeof s.optionValue === "string" ? s.optionValue : "" }, touched: true };
    }
    return { sel: EMPTY_RUNNER_SELECTION, touched: false };
  }, [initialProposal.id, initialProposal.payload.provider, initialProposal.payload.model, initialProposal.payload.model_options]);

  const [modelSelection, setModelSelection] = useState<RunnerModelSelection>(initialModel.sel);
  const [modelTouched, setModelTouched] = useState(initialModel.touched);
  const [busy, setBusy] = useState<"approve" | "reject" | "open" | "status" | "reopen" | "locate" | "stop" | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(initialProposal.last_error ?? null);
  const [rejectOpen, setRejectOpen] = useState(false);
  const [rejectReason, setRejectReason] = useState("");
  const [liveStatus, setLiveStatus] = useState<LiveSessionSummary | null>(null);
  const copyId = useCopyFeedback(1400);
  const patchForm = useCallback((patch: Partial<SessionFormState>) => setForm((f) => ({ ...f, ...patch })), []);

  // Proposals this card pushed up itself (pre-dispatch / design updates): adopt them without wiping unsaved form edits.
  const selfPushed = useRef<ActionProposal | null>(null);
  const adoptProposal = useCallback((next: ActionProposal) => {
    selfPushed.current = next; setProposal(next); onUpdated?.(next);
  }, [onUpdated]);
  useEffect(() => {
    if (initialProposal === selfPushed.current) { setProposal(initialProposal); return; }
    setProposal(initialProposal); setForm(formFromProposal(initialProposal));
    setErrorMsg(initialProposal.last_error ?? null); setModelSelection(initialModel.sel); setModelTouched(initialModel.touched); setCustomPath(null);
  }, [initialProposal, initialModel]);
  useEffect(() => { setLiveStatus(null); setDetailsOpen(false); }, [initialProposal.id]);
  useEffect(() => {
    let cancelled = false;
    void loadRunnerModelsCached().then((res) => { if (!cancelled) setRunnerModels(res); }).catch(() => {});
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
    // A task-session card's own folder is offered as the "session folder" option, never as a repo.
    if (seen.has(proposal.payload.repo_path) || isOwnSessionDir(proposal)) return entries;
    const own: DomainRepo = { name: proposal.payload.repo_name, path: proposal.payload.repo_path, exists: true, is_git: proposal.payload.use_worktree, default_branch: proposal.payload.base_ref, keywords: [], source: "proposal" };
    return [{ repo: own, domain: proposal.domain }, ...entries];
  }, [loadedRepos, allRepos, proposal]);

  const taskSession = isTaskSession(proposal);
  const selectedRepo = customPath !== null || form.session ? undefined : (selectableRepos.find((e) => e.repo.path === form.repoPath) ?? selectableRepos[0])?.repo;
  const repoOptions = useMemo<SelectOption[]>(() => [
    ...(taskSession ? [{ value: SESSION_DIR_OPTION, label: tc.sessionDir, description: tc.sessionDirDesc }] : []),
    ...selectableRepos.map(({ repo, domain }) => ({ value: repo.path, label: repo.name, description: domain === proposal.domain ? repo.path : `${domains.labelOf(domain)} · ${repo.path}` })),
    { value: CUSTOM_REPO, label: tc.customPath, description: tc.customPathDesc },
  ], [taskSession, selectableRepos, proposal.domain, domains, tc]);
  // Session folders (own or a non-git directory) get `inputs/` copied on approval; repo workspaces only list them.
  const copiesInputs = form.session || selectedRepo?.is_git === false;
  const attachmentNotes = useMemo(() => proposal.payload.source_attachments ?? [], [proposal.payload.source_attachments]);
  // The "add by hand" hint only when nothing could be collected from the source messages.
  const collectedAny = form.inputs.some(isThirdParty) || attachmentNotes.some((n) => n.status === "pending_pick");
  const sourceHasFiles = useMemo(() => mentionsSourceFiles(`${sourceText ?? ""}\n${proposal.payload.prompt}`), [sourceText, proposal.payload.prompt]) && !collectedAny;

  // Moving an untouched card to the other task type re-resolves its default model on the server (design §16); the
  // server's own preview (`task_defaults`) is shown here. The owner's pick, a model the brain named, and cards drafted
  // before default models keep their model.
  const storedType = typeOfKind(proposal.payload.workspace_kind);
  const formType: TaskType = form.session || selectedRepo?.is_git === false ? "general" : "code";
  const storedSource = proposal.payload.model_source;
  const reResolves = !modelTouched && Boolean(storedSource) && storedSource !== "explicit" && formType !== storedType;
  const preview = reResolves ? runnerModels?.task_defaults?.[formType] ?? null : null;
  const shownSelection = preview ? toRunnerSelection(preview.provider, preview.model, preview.options) : modelSelection;
  const sourceLabel = (source: ModelSource | undefined, type: TaskType) => {
    const key = sourceKey(source, type);
    return key ? tc.modelSource[key] : null;
  };
  const shownSourceLabel = modelTouched ? null : sourceLabel(preview?.source ?? storedSource, preview ? formType : storedType);
  const pickModel = (next: RunnerModelSelection) => { setModelSelection(next); setModelTouched(true); };

  const editable = proposal.status === "pending_approval" || proposal.status === "failed";
  const isExecuted = proposal.status === "executed";
  const isRejected = proposal.status === "rejected" || proposal.status === "expired";
  const activeProv = (runnerModels?.providers ?? []).find((p) => p.id === modelSelection.provider);
  const activeOptDesc = activeProv?.models.find((m) => m.id === modelSelection.model)?.option ?? activeProv?.models.find((m) => m.option)?.option ?? null;
  const supportsOpenExternal = Boolean(runnerModels?.capabilities?.supports_open_external);

  function handleRepoChange(nextPath: string) {
    // A new target never inherits the previous repo's base ref; worktree follows whether it is git.
    if (nextPath === SESSION_DIR_OPTION) { setCustomPath(null); patchForm({ session: true }); return; }
    if (nextPath === CUSTOM_REPO) { setCustomPath(""); patchForm({ session: false, repoPath: "", baseRef: "", useWorktree: true }); return; }
    setCustomPath(null);
    const m = selectableRepos.find((e) => e.repo.path === nextPath)?.repo;
    patchForm({ session: false, repoPath: nextPath, baseRef: m?.default_branch ?? "", useWorktree: m?.is_git ?? true });
  }

  /** The approve payload of the current form (shared by the card's own approve and its task group's). */
  function buildApprove(): { payload: SessionApprovePayload; pref: Partial<RunnerModelSelection> | null } | { error: string; openDetails?: boolean } {
    const [cleanTitle, cleanPrompt] = [form.title.trim(), form.prompt.trim()];
    if (!cleanTitle || !cleanPrompt) return { error: tc.needTitlePrompt, openDetails: true };
    if (!form.session && !form.repoPath.trim()) return { error: tc.needPath };
    const [cleanProvider, cleanModel] = [modelSelection.provider.trim(), modelSelection.model.trim()];
    if (modelTouched && cleanProvider && !cleanModel) return { error: tc.needModel };
    const optId = modelSelection.optionId.trim() || activeOptDesc?.id || "";
    const optVal = modelSelection.optionValue.trim();
    return {
      pref: modelTouched ? { provider: cleanProvider, model: cleanModel, optionId: optId || undefined, optionValue: optVal || undefined } : null,
      payload: {
          ...(form.session
            ? { workspace_kind: "session_dir" as const, use_worktree: false, design_first: false }
            : {
              repo_path: form.repoPath.trim(), repo_name: customPath !== null ? undefined : selectedRepo?.name ?? proposal.payload.repo_name,
              use_worktree: form.useWorktree, design_first: form.designFirst,
              base_ref: form.useWorktree ? form.baseRef.trim() || undefined : undefined,
              branch: form.useWorktree ? form.branch.trim() || undefined : undefined,
            }),
          title: cleanTitle, prompt: cleanPrompt,
          ...(modelTouched ? {
            provider: cleanProvider, model: cleanModel,
            model_options: cleanProvider && cleanModel && optId && optVal ? { [optId]: optVal } : {},
          } : {}),
          open_app: form.openApp, move_todo_to_active: form.moveTodo,
          ...(proposal.payload.context_files ? { context_files: proposal.payload.context_files } : {}),
          ...(taskSession ? { acceptance: cleanAcceptance(form.acceptance), inputs: form.inputs.map(inputParam) } : {}),
          ...(taskSession && Object.keys(form.picks).length > 0 ? { attachment_picks: Object.entries(form.picks).map(([key, attachment_id]) => ({ key, attachment_id })) } : {}),
      },
    };
  }

  // Task group member: the group card asks for the latest edits when the owner approves the whole group.
  const buildRef = useRef(buildApprove);
  buildRef.current = buildApprove;
  const groupHeld = Boolean(groupMember?.held) && proposal.status === "pending_approval";
  const registerGroup = groupMember?.register;
  useEffect(() => {
    if (!groupHeld || !registerGroup) return;
    registerGroup(proposal.id, () => {
      const built = buildRef.current();
      if ("error" in built) { setGroupExpanded(true); if (built.openDetails) setDetailsOpen(true); setErrorMsg(built.error); return { ok: false, error: built.error }; }
      return { ok: true, hash: proposal.content_hash, payload: built.payload };
    });
    return () => registerGroup(proposal.id, null);
  }, [groupHeld, registerGroup, proposal.id, proposal.content_hash]);

  async function handleApprove() {
    if (busy) return;
    const built = buildApprove();
    if ("error" in built) { if (built.openDetails) setDetailsOpen(true); setErrorMsg(built.error); return; }

    setBusy("approve"); setErrorMsg(null);
    try {
      const res = await approveSessionProposal({ domain: proposal.domain, id: proposal.id, expected_hash: proposal.content_hash, payload: built.payload });
      if (built.pref) writeJsonStorage(RUNNER_MODEL_PREF_KEY, built.pref);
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
      const res = await fetchSessionProposalStatus(proposal.domain, proposal.id);
      if (isCancelled?.()) return;
      setLiveStatus(parseSessionStatus(res.snapshot ?? {}));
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

  const executedSessionId = isExecuted ? proposal.receipt?.session_id ?? null : null;
  useEffect(() => {
    if (!executedSessionId) return;
    let cancelled = false;
    void pollLiveStatus(true, false, () => cancelled);
    return () => { cancelled = true; };
  }, [executedSessionId, pollLiveStatus]);

  useEffect(() => {
    if (!executedSessionId || !liveStatus?.isActive) return;
    const timer = window.setInterval(() => void pollLiveStatus(true), 8000);
    return () => window.clearInterval(timer);
  }, [executedSessionId, liveStatus?.isActive, pollLiveStatus]);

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
  // Full-auto mode (design task-sessions.md §15): queued / running badges and the owner's stop switch.
  const autoState = proposal.auto_state ?? null;
  const autoQueued = proposal.status === "pending_approval" && autoState === "queued";
  const autoRunning = isExecuted && autoState === "started" && !receipt?.harvested_at;
  // Held for its attachments (§15.4): WeChat files not downloaded yet, or ambiguous ones to pick.
  const autoWaiting = autoQueued && proposal.waiting_inputs ? proposal.waiting_inputs : null;
  const autoChip = (() => {
    if (autoWaiting) return tc.autoWaiting;
    if (autoQueued) return tc.autoQueued;
    if (autoRunning) return tc.autoRunning;
    if (autoState === "stopped") return tc.autoStopped;
    return proposal.approved_by === "auto" ? tc.autoStarted : null;
  })();
  const autoChipClass = (() => {
    if (autoState === "stopped") return "border-stone-200 bg-stone-50 text-stone-500";
    if (autoWaiting) return "border-amber-200 bg-amber-50 text-amber-700";
    return "border-violet-200 bg-violet-50 text-violet-700";
  })();
  const canStopAuto = autoState === "queued" || autoState === "started";
  const stopButton = canStopAuto ? (
    <Tooltip content={tc.autoStopTip}>
      <span className="inline-flex">
        <Button variant="danger-ghost" size="xs" loading={busy === "stop"} disabled={busy !== null} onClick={() => void handleStopAuto()}>
          {busy !== "stop" && <OctagonX className="h-3 w-3" />}{tc.autoStop}
        </Button>
      </span>
    </Tooltip>
  ) : null;
  async function handleStopAuto() {
    if (busy) return;
    setBusy("stop");
    try {
      const res = await stopAutoCard(proposal.domain, proposal.id);
      setProposal(res.proposal); onUpdated?.(res.proposal); onToast?.(tc.autoStoppedToast);
    } catch (err) { onToast?.(errMsg(err, tc.autoStopFailed)); }
    finally { setBusy(null); }
  }
  const ownSessionDir = isOwnSessionDir(proposal);
  const optionsLabel = form.session ? tc.optionsSession : tc.options;
  const createLabel = form.designFirst && !form.session ? tc.approveDesign : tc.approveCreate;
  const approveLabel = proposal.status === "failed" ? tc.retry : createLabel;
  const displayTitle = plainTitle(form.title || proposal.payload.title);
  const displayReason = proposal.payload.reason?.trim() ?? "";
  const receiptModel = liveStatus?.model || receipt?.model || proposal.payload.model;
  const receiptEffortVal = Object.values(proposal.payload.model_options ?? {})[0];
  const receiptEffort = receiptEffortVal ? getEffortDisplay(receiptEffortVal) : null;
  const receiptSourceLabel = sourceLabel(proposal.payload.model_source, storedType);
  const executedRunner = receipt?.runner_id ? runnerModels?.runners?.find((r) => r.id === receipt.runner_id) : null;
  const canOpenExternal = executedRunner ? executedRunner.capabilities.supports_open_external : supportsOpenExternal;

  return (
    <DecisionCard
      state={cardState} accent="indigo" icon={Terminal} title={tc.title} compact={compact} active={isLiveRunning || proposal.status === "executing"}
      chips={domainLabel || inferredLabel || isAuto || autoChip || groupMember?.badge || groupMember?.warnBadge ? (<>
        {inferredLabel ? (
          <Tooltip content={proposal.domain_reason || inferredLabel}><span><CardChip className="border-sky-200 bg-sky-50 text-sky-700">{inferredLabel}</CardChip></span></Tooltip>
        ) : domainLabel && <CardChip>{domainLabel}</CardChip>}
        {isAuto && <CardChip className="border-violet-200 bg-violet-50 text-violet-700">{tc.autoDrafted}</CardChip>}
        {autoChip && <CardChip className={autoChipClass}>{autoChip}</CardChip>}
        {groupMember?.badge && <CardChip className="border-indigo-200 bg-indigo-50 text-indigo-700">{groupMember.badge}</CardChip>}
        {groupMember?.warnBadge && <CardChip className="border-amber-200 bg-amber-50 text-amber-700">{groupMember.warnBadge}</CardChip>}
      </>) : undefined}
      status={<StatusPill tone={badgeCfg.tone} icon={"icon" in badgeCfg ? badgeCfg.icon : undefined} spin={"spin" in badgeCfg ? badgeCfg.spin : undefined}>{tc.status[statusKey]}</StatusPill>}
    >
      {autoWaiting && (
        <div className="mt-2.5 flex flex-wrap items-start justify-between gap-2 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2 text-xs text-amber-900">
          <div className="min-w-0 flex-1 space-y-0.5 leading-relaxed">
            {autoWaiting.files.length > 0 && <div className="break-words font-medium">{tc.autoWaitingFiles(autoWaiting.files.join(tc.autoWaitingSep))}</div>}
            {(autoWaiting.picks?.length ?? 0) > 0 && <div className="break-words font-medium">{tc.autoWaitingPicks((autoWaiting.picks ?? []).join(tc.autoWaitingSep))}</div>}
            <div className="text-amber-800">{tc.autoWaitingHint}</div>
          </div>
          {stopButton}
        </div>
      )}
      {autoQueued && !autoWaiting && (
        <div className="mt-2.5 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-violet-200/80 bg-violet-50/60 px-3 py-2 text-xs text-violet-800">
          <span className="min-w-0 flex-1 leading-relaxed">{tc.autoQueuedHint}</span>
          {stopButton}
        </div>
      )}
      {!autoQueued && editable && proposal.auto_note && <p className="mt-2 text-xs leading-relaxed text-amber-700">{proposal.auto_note}</p>}
      {showContext && !isRejected && !isExecuted && (displayTitle || displayReason) && (
        <div className="mt-2.5 space-y-1">
          {displayTitle && <div className="text-sm font-semibold leading-snug text-stone-900">{displayTitle}</div>}
          {displayReason && plainTitle(displayReason) !== displayTitle && <p className="text-xs leading-relaxed text-stone-500">{displayReason}</p>}
        </div>
      )}

      {groupHeld && !groupExpanded && (
        <div className="mt-2 flex items-center justify-between gap-2 text-xs text-stone-500">
          <span className="min-w-0 truncate">{ownSessionDir ? tc.sessionDir : proposal.payload.repo_name}{proposal.payload.acceptance?.length ? ` · ${tc.groupAcceptance(proposal.payload.acceptance.length)}` : ""}</span>
          <Button variant="ghost" size="xs" onClick={() => setGroupExpanded(true)} className="text-stone-500 hover:text-stone-800">
            <SlidersHorizontal className="h-3 w-3" />{tc.groupEdit}
          </Button>
        </div>
      )}

      {editable && (!groupHeld || groupExpanded) && (
        <div className="mt-3 space-y-2.5">
          {todoDone && (
            <div className="flex items-start gap-2 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2 text-xs leading-relaxed text-amber-900">
              <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" />
              <span>{tc.todoDoneWarn(form.moveTodo)}</span>
            </div>
          )}

          <div className={`grid grid-cols-1 gap-2.5 ${compact ? "" : "sm:grid-cols-[minmax(0,1fr)_minmax(0,1.8fr)]"}`}>
            <div className="min-w-0 space-y-1">
              <label className="flex items-center gap-1.5 text-xs font-medium text-stone-500">{form.session ? <FolderOpen className="h-3.5 w-3.5 text-stone-400" /> : <FolderGit2 className="h-3.5 w-3.5 text-stone-400" />}{tc.repo}</label>
              <Select value={workspaceValue(form.session, customPath, form.repoPath)} onValueChange={handleRepoChange} options={repoOptions} size="md" disabled={busy !== null} aria-label={tc.repoAria} triggerClassName="h-9 w-full px-3 text-sm font-medium text-stone-800" contentClassName="max-w-[min(520px,calc(100vw-2rem))]" />
              {customPath !== null && (
                <Input size="sm" type="text" value={customPath} disabled={busy !== null} autoFocus placeholder="/Users/you/code/project" aria-label={tc.customPathAria}
                  onChange={(e) => { setCustomPath(e.target.value); patchForm({ repoPath: e.target.value }); }} className="bg-stone-50/70 font-mono text-xs focus:bg-white" />
              )}
            </div>
            <div className="min-w-0 space-y-1">
              <label className="flex items-center gap-1.5 text-xs font-medium text-stone-500">
                <Cpu className="h-3.5 w-3.5 text-stone-400" />{tc.model}
                {shownSourceLabel && <span className="font-normal text-stone-400">· {shownSourceLabel}</span>}
              </label>
              <RunnerModelPicker runnerModels={runnerModels} value={shownSelection} onChange={pickModel} disabled={busy !== null} />
            </div>
          </div>

          {taskSession && (
            <div className="space-y-3 rounded-lg border border-stone-200/80 bg-white/80 p-3">
              <AcceptanceEditor items={form.acceptance} disabled={busy !== null} onChange={(acceptance) => patchForm({ acceptance })} />
              {(copiesInputs || form.inputs.length > 0 || attachmentNotes.length > 0) && (
                <div className="border-t border-stone-100 pt-2.5">
                  <InputsEditor
                    items={form.inputs} disabled={busy !== null} sessionDir={copiesInputs} sourceHasFiles={sourceHasFiles} onChange={(inputs) => patchForm({ inputs })}
                    notes={attachmentNotes} picks={form.picks}
                    onPick={(key, id) => {
                      const picks = { ...form.picks };
                      if (id) picks[key] = id; else delete picks[key];
                      patchForm({ picks });
                    }}
                  />
                </div>
              )}
            </div>
          )}

          <Collapsible open={detailsOpen}>
            <div className="space-y-3 rounded-lg border border-stone-200/80 bg-white/80 p-3">
              <div className="space-y-1">
                <label className="text-xs font-medium text-stone-500">{tc.sessionTitle}</label>
                <Input size="sm" type="text" value={form.title} disabled={busy !== null} onChange={(e) => patchForm({ title: e.target.value })} />
              </div>
              {!form.session && <div className="space-y-2">
                <CheckLabel checked={form.useWorktree} disabled={busy !== null || selectedRepo?.is_git === false} onChange={(useWorktree) => patchForm({ useWorktree })} label={tc.worktree} icon={<GitBranch className="h-3.5 w-3.5 shrink-0 text-indigo-600" />} className="gap-2 text-xs font-medium text-stone-700" />
                <Collapsible open={form.useWorktree}>
                  <div className="grid grid-cols-1 gap-2 pt-0.5 sm:grid-cols-2">
                    <div className="space-y-0.5"><span className="text-2xs font-medium text-stone-400">{tc.baseRef}</span><Input size="sm" type="text" value={form.baseRef} disabled={busy !== null} onChange={(e) => patchForm({ baseRef: e.target.value })} placeholder="origin/main" className="bg-stone-50/70 font-mono text-xs focus:bg-white" /></div>
                    <div className="space-y-0.5"><span className="text-2xs font-medium text-stone-400">{tc.branch}</span><Input size="sm" type="text" value={form.branch} disabled={busy !== null} onChange={(e) => patchForm({ branch: e.target.value })} placeholder="zeno/fix-task" className="bg-stone-50/70 font-mono text-xs focus:bg-white" /></div>
                  </div>
                </Collapsible>
              </div>}
              <div className="space-y-1">
                <label className="text-xs font-medium text-stone-500">{tc.prompt}</label>
                <Textarea value={form.prompt} disabled={busy !== null} onChange={(e) => patchForm({ prompt: e.target.value })} rows={8} className="resize-y p-2.5 text-xs leading-relaxed text-stone-800" />
              </div>
              <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 pt-0.5 text-xs text-stone-600">
                {supportsOpenExternal && <CheckLabel checked={form.openApp} disabled={busy !== null} onChange={(openApp) => patchForm({ openApp })} label={tc.openApp} />}
                {!form.session && <CheckLabel checked={form.designFirst} disabled={busy !== null} onChange={(designFirst) => patchForm({ designFirst })} label={tc.designFirst} />}
                {proposal.todo_id && <CheckLabel checked={form.moveTodo} disabled={busy !== null} onChange={(moveTodo) => patchForm({ moveTodo })} label={tc.moveTodo} />}
              </div>
            </div>
          </Collapsible>

          {!form.session && <PreDispatchBlock proposal={proposal} formRepoPath={form.repoPath} onProposal={adoptProposal} onToast={onToast} />}

          {errorMsg && <div className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs leading-relaxed text-rose-700">{errorMsg}</div>}

          <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
            <button type="button" onClick={() => setDetailsOpen((v) => !v)} className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-2 py-1 text-xs font-medium text-stone-500 transition hover:bg-stone-100 hover:text-stone-800">
              <SlidersHorizontal className="h-3.5 w-3.5 text-stone-400" />
              <span>{detailsOpen ? tc.collapseOptions : optionsLabel}</span>
              <ChevronDown className={`h-3 w-3 transition-transform duration-200 ${detailsOpen ? "rotate-180" : ""}`} />
            </button>
            <div className="ml-auto flex flex-wrap items-center gap-2">
              {!form.session && (
                <Tooltip content={tc.locateTip}>
                  <span className="inline-flex">
                    <Button variant="secondary" size="sm" loading={busy === "locate"} disabled={busy !== null || pdActive} onClick={() => void handleLocate()}>
                      {busy !== "locate" && <FileSearch className="h-3.5 w-3.5" />}{pdActive ? tc.locating : proposal.predispatch ? tc.relocate : tc.locate}
                    </Button>
                  </span>
                </Tooltip>
              )}
              <Button variant="ghost" size="sm" disabled={busy !== null} onClick={() => { setRejectReason(""); setRejectOpen(true); }} className="text-stone-500 hover:text-stone-800">
                {busy === "reject" && <Loader2 className="h-3.5 w-3.5 animate-spin" />}{t.common.cancel}
              </Button>
              {groupHeld ? (
                <Button variant="secondary" size="sm" disabled={busy !== null} onClick={() => setGroupExpanded(false)}>{tc.groupCollapse}</Button>
              ) : (
                <Button variant="primary" size="sm" disabled={busy !== null || pdActive} onClick={() => void handleApprove()} className="bg-indigo-600 text-white hover:bg-indigo-700">
                  {busy === "approve" ? <><Loader2 className="h-3.5 w-3.5 animate-spin" />{tc.creating}</> : <><Terminal className="h-3.5 w-3.5" />{approveLabel}</>}
                </Button>
              )}
            </div>
          </div>
        </div>
      )}

      {isExecuted && receipt && (
        <div className="mt-2.5 space-y-2.5">
          {showContext && <div className="text-sm font-semibold leading-snug text-stone-900">{plainTitle(receipt.title)}</div>}
          <div className="flex flex-wrap items-center gap-1.5 text-xs text-stone-600">
            <span className="inline-flex items-center gap-1 rounded-md border border-stone-200 bg-white px-2 py-0.5 font-medium text-stone-700">{ownSessionDir ? <><FolderOpen className="h-3 w-3 text-stone-400" />{tc.sessionDir}</> : <><FolderGit2 className="h-3 w-3 text-stone-400" />{proposal.payload.repo_name}</>}</span>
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
                {receiptSourceLabel && <span className="font-sans text-stone-400">· {receiptSourceLabel}</span>}
              </span>
            )}
            <Tooltip content={tc.copySession}><button type="button" onClick={() => copyId.copy(receipt.session_id)} aria-label={tc.copySession} className="inline-flex items-center gap-1 rounded-md border border-stone-200 bg-stone-50 px-2 py-0.5 font-mono text-xs text-stone-600 transition hover:bg-stone-100">
              <span>{receipt.session_id.slice(0, 12)}…</span>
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
            {canOpenExternal && (
              <Button variant="secondary" size="xs" disabled={busy !== null} onClick={() => void runAction("open", async () => { await openSessionExternal(proposal.domain, proposal.id); onToast?.(tc.opened); }, tc.openFailed)}>
                {busy === "open" ? <Loader2 className="h-3 w-3 animate-spin" /> : <Terminal className="h-3 w-3" />}{tc.openExternal}
              </Button>
            )}
            {receipt.link && <a href={receipt.link} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 rounded-lg border border-stone-200 bg-white px-2.5 py-1 text-xs font-medium text-stone-700 transition hover:bg-stone-50">{tc.openLink}<ExternalLink className="h-3 w-3 text-stone-400" /></a>}
            <Button variant="ghost" size="xs" disabled={busy !== null} onClick={() => !busy && void pollLiveStatus(false)} className="text-stone-500 hover:text-stone-900">
              <RefreshCw className={`h-3 w-3 ${busy === "status" ? "animate-spin" : ""}`} />{tc.refresh}
            </Button>
            {stopButton}
          </div>

          {taskSession && ((proposal.payload.acceptance ?? []).length > 0 || (proposal.payload.inputs ?? []).length > 0) && (
            <div className="space-y-2.5 rounded-lg border border-stone-200/80 bg-white/80 px-3 py-2.5">
              <AcceptanceList items={proposal.payload.acceptance ?? []} />
              <InputList items={proposal.payload.inputs ?? []} />
            </div>
          )}

          {receipt.delivery && <TaskDeliveryPanel proposal={proposal} />}

          {isDesignGate(designPhase) && <DesignReviewSection proposal={proposal} onProposal={adoptProposal} onStale={refreshStatusSilently} onToast={onToast} />}

          {proposal.kind === "task_session" && <VerificationPanel proposal={proposal} onToast={onToast} runBlockedReason={isDesignGate(designPhase) ? tc.designBlocksRun : null} />}
        </div>
      )}

      {isRejected && <div className="mt-2 truncate text-xs text-stone-500">{showContext ? `${plainTitle(proposal.payload.title)} · ` : ""}{ownSessionDir ? tc.sessionDir : proposal.payload.repo_name}</div>}
      {isRejected && proposal.reject_reason && <p className="mt-1 break-words text-xs leading-relaxed text-stone-500">{tc.rejectReason(proposal.reject_reason)}</p>}

      <Dialog open={rejectOpen} onOpenChange={(v) => { if (!v && busy !== "reject") setRejectOpen(false); }}>
        <DialogContent className="z-[60] max-w-md p-5" overlayClassName="z-[60]" aria-label={tc.rejectTitle}>
          <DialogTitle className="text-base font-semibold text-stone-900">{tc.rejectTitle}</DialogTitle>
          <p className="mt-1.5 text-xs leading-relaxed text-stone-500">{tc.rejectDesc}</p>
          <NoteField value={rejectReason} onChange={setRejectReason} placeholder={tc.rejectPlaceholder} disabled={busy === "reject"} />
          <div className="mt-4 flex justify-end gap-2">
            <Button variant="secondary" size="md" disabled={busy === "reject"} onClick={() => setRejectOpen(false)}>{tc.rejectKeep}</Button>
            <Button variant="danger" size="md" loading={busy === "reject"} onClick={() => void runAction("reject", async () => {
              const res = await rejectSessionProposal(proposal.domain, proposal.id, rejectReason.trim() || undefined);
              setRejectOpen(false); setProposal(res.proposal); onUpdated?.(res.proposal); onToast?.(tc.cancelled);
            }, tc.cancelFailed, true)}>{tc.rejectConfirm}</Button>
          </div>
        </DialogContent>
      </Dialog>
    </DecisionCard>
  );
}
