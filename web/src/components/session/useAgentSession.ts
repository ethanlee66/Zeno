import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  fetchProposals, fetchSessionQueue, inspectLocalDirectory, removeSessionQueueItem,
  resumeSessionQueue, sendSessionMessage, stopTaskSession,
} from "../../api";
import { useDomains } from "../../domains";
import { useT } from "../../i18n";
import { pickLocalDirectory } from "../../notesApi";
import type { SessionNextInput } from "../../sessionDetailTypes";
import type {
  ActionProposal, DomainId, DomainRepo, RunnerModelsResponse,
  SessionQueuedTurnView, SessionQueueView, TaskType,
} from "../../types";
import { errMsg, readJsonStorage, writeJsonStorage } from "../../utils/common";
import type { SessionScope } from "../../utils/sessionScope";
import type { ToastFn } from "../../utils/useTodoActions";
import {
  EMPTY_RUNNER_SELECTION, isEmptySelection, loadRunnerModelsCached,
  subscribeRunnerModelsInvalidated, taskDefaultSelection, type RunnerModelSelection,
} from "../RunnerModelPicker";
import { useReplyDraft } from "../html-view/useReplyDraft";
import { toParam, useTodoAttachments } from "../todo-workbench/useTodoAttachments";
import { clearComposerDraft, getComposerDraft, updateComposerDraft, useComposerDraft } from "./composerDrafts";
import type { ResendTurn, SessionWorkspaceChoice } from "./sessionTypes";

const MAX_RECENT_CUSTOM_DIRS = 6;
const customDirsStorageKey = (domain: DomainId) => `zeno.todo.customDirs.${domain}`;

function loadRecentCustomDirs(domain: DomainId): DomainRepo[] {
  const raw = readJsonStorage<unknown>(customDirsStorageKey(domain), []);
  if (!Array.isArray(raw)) return [];
  return raw.filter((item): item is DomainRepo => (
    Boolean(item && typeof item === "object" && typeof (item as DomainRepo).path === "string" && typeof (item as DomainRepo).name === "string")
  )).slice(0, MAX_RECENT_CUSTOM_DIRS);
}

/** The model a card's session runs on (what was dispatched, else what the card asks for). */
export function proposalSelection(p: ActionProposal): RunnerModelSelection {
  const [optionId = "", optionValue = ""] = Object.entries(p.payload.model_options ?? {})[0] ?? [];
  return {
    runnerId: p.receipt?.runner_id || undefined,
    provider: p.receipt?.provider || p.payload.provider || "",
    model: p.receipt?.model || p.payload.model || "",
    optionId, optionValue,
  };
}

/** Task type of a send into `ws`, as the approval card computes it: session folder or non-git directory ⇒ general. */
export const workspaceTaskType = (ws: SessionWorkspaceChoice): TaskType =>
  (ws.kind === "session_dir" || ws.repo.is_git === false ? "general" : "code");

/** Runner / model fields of a send. `picked` (the owner used the picker) with nothing selected = back to the default. */
export function modelSendFields(sel: RunnerModelSelection, picked: boolean, canReuse: boolean) {
  const override = canReuse && picked;
  if (isEmptySelection(sel)) return override ? { follow_default: true } : {};
  const options = sel.optionId && sel.optionValue ? { [sel.optionId]: sel.optionValue } : undefined;
  return {
    ...(sel.runnerId ? { runner_id: sel.runnerId } : {}),
    ...(sel.provider ? { provider: sel.provider } : {}),
    ...(sel.model || override ? { model: sel.model } : {}),
    ...(options || override ? { model_options: options ?? {} } : {}),
  };
}

/** Files the owner had added to a turn that is sent again (the automatic ones are found again by the backend). */
function resendInputFields(turn: ResendTurn, canReuse: boolean) {
  const params = turn.inputs.filter((r) => !r.auto).map(toParam).filter((p) => p !== null);
  if (!params.length) return {};
  return canReuse ? { inputs: params } : { extra_inputs: params };
}

export interface UseAgentSessionOptions {
  domain: DomainId;
  /** The to-do, or for a child topic without one the session itself: it keeps its own workspace and never starts another. */
  todoId?: string;
  proposalId?: string;
  entityKey: string;
  /** Changes when the session changed outside this view. */
  workbenchProposalSig: string;
  repos: DomainRepo[];
  matchedRepo: DomainRepo | null;
  onChanged?: () => void;
  onTurnSettledExtra?: () => void;
  onToast?: ToastFn;
}

export function useAgentSession({
  domain,
  todoId,
  proposalId,
  entityKey,
  workbenchProposalSig,
  repos,
  matchedRepo,
  onChanged,
  onTurnSettledExtra,
  onToast,
}: UseAgentSessionOptions) {
  const tw = useT().todos.workbench;
  const domains = useDomains();
  const scope = useMemo<SessionScope>(
    () => (todoId ? { domain, todoId } : { domain, proposalId: proposalId ?? "" }),
    [domain, proposalId, todoId],
  );
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const entityKeyRef = useRef(entityKey);
  entityKeyRef.current = entityKey;
  const mountedRef = useRef(false);
  const drainTimerRef = useRef<number | null>(null);

  const [proposals, setProposals] = useState<ActionProposal[]>([]);
  const [loadedEntityKey, setLoadedEntityKey] = useState("");
  const [sessionRunning, setSessionRunning] = useState(false);
  const sessionRunningRef = useRef(sessionRunning);
  sessionRunningRef.current = sessionRunning;
  const [liveBranch, setLiveBranch] = useState("");
  const [reloadSignal, setReloadSignal] = useState(0);

  const { text, sending } = useComposerDraft(entityKey);
  const setText = useCallback((next: string | ((prev: string) => string)) => {
    updateComposerDraft(entityKey, (d) => ({ text: typeof next === "function" ? next(d.text) : next }));
  }, [entityKey]);
  const [stopping, setStopping] = useState(false);
  const [pickingDir, setPickingDir] = useState(false);
  const [useWorktree, setUseWorktree] = useState(true);
  const [customDirs, setCustomDirs] = useState<DomainRepo[]>(() => loadRecentCustomDirs(domain));
  const [manualWs, setManualWs] = useState<SessionWorkspaceChoice | null>(null);

  const [runnerModels, setRunnerModels] = useState<RunnerModelsResponse | null>(null);
  const [modelSel, setModelSel] = useState<RunnerModelSelection>(EMPTY_RUNNER_SELECTION);
  const userPickedModelRef = useRef(false);

  const [queue, setQueue] = useState<SessionQueueView | null>(null);
  const [queueBusyId, setQueueBusyId] = useState<string | null>(null);
  const [resumingQueue, setResumingQueue] = useState(false);

  const [reportedNext, setReportedNext] = useState<{ proposalId: string; next: SessionNextInput } | null>(null);
  /** The prediction already sent: a click that arrives late must not send it again. */
  const sentNextRef = useRef<SessionNextInput | null>(null);

  const proposalsLoaded = loadedEntityKey === entityKey;

  useEffect(() => {
    setCustomDirs(loadRecentCustomDirs(domain));
  }, [domain]);

  useEffect(() => {
    mountedRef.current = true;
    setProposals([]);
    setSessionRunning(false);
    setLiveBranch("");
    setReloadSignal(0);
    setReportedNext(null);
    setStopping(false);
    setPickingDir(false);
    setManualWs(null);
    setUseWorktree(true);
    setQueue(null);
    setQueueBusyId(null);
    setResumingQueue(false);
    userPickedModelRef.current = false;
    setModelSel(EMPTY_RUNNER_SELECTION);
    return () => {
      mountedRef.current = false;
      if (drainTimerRef.current !== null) window.clearTimeout(drainTimerRef.current);
      drainTimerRef.current = null;
    };
  }, [entityKey]);

  const loadProposals = useCallback(async (sessionLive = false): Promise<ActionProposal[] | null> => {
    if (!domain || !(todoId || proposalId)) return null;
    const key = entityKeyRef.current;
    try {
      const res = await fetchProposals({ domain, todoId, id: proposalId, ...(sessionLive ? { sessionLive: true } : {}) });
      if (entityKeyRef.current !== key) return null;
      const filtered = (res.proposals ?? []).filter((p) => p.status !== "rejected" && p.status !== "expired");
      setProposals(filtered);
      return filtered;
    } catch {
      return null;
    }
  }, [domain, proposalId, todoId]);

  const shownKeyRef = useRef("");
  useEffect(() => {
    let cancelled = false;
    const key = entityKey;
    // Not the first load of this session: another surface sent to it, so its messages are read again too.
    const again = shownKeyRef.current === key;
    shownKeyRef.current = key;
    void fetchProposals({ domain, todoId, id: proposalId })
      .then((res) => {
        if (!cancelled) {
          setProposals((res.proposals ?? []).filter((p) => p.status !== "rejected" && p.status !== "expired"));
          if (again && !sessionRunningRef.current) setReloadSignal((n) => n + 1);
        }
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled) setLoadedEntityKey(key);
      });
    return () => { cancelled = true; };
  }, [domain, proposalId, todoId, entityKey, workbenchProposalSig]);

  const sessionProposals = useMemo(() => {
    return proposals
      .filter((p) => p.status === "executing" || p.status === "executed" || p.status === "failed")
      .slice()
      .sort((a, b) => a.created_at.localeCompare(b.created_at));
  }, [proposals]);

  const activeProposal = useMemo(() => {
    if (!sessionProposals.length) return null;
    return sessionProposals
      .slice()
      .sort((a, b) => (b.updated_at || b.created_at).localeCompare(a.updated_at || a.created_at))[0] ?? null;
  }, [sessionProposals]);

  const effectiveRunning = sessionRunning || Boolean(
    activeProposal && (activeProposal.status === "executing" || activeProposal.session_active),
  );

  const hasBoundSession = Boolean(
    activeProposal
    && activeProposal.status === "executed"
    && !activeProposal.receipt?.workspace_reclaimed_at,
  );

  const reportNextInput = useCallback((proposalId: string, next: SessionNextInput | null) => {
    setReportedNext(next ? { proposalId, next } : null);
  }, []);
  // Only for the session the next message goes to.
  const nextInput = hasBoundSession && reportedNext?.proposalId === activeProposal?.id ? reportedNext?.next ?? null : null;

  const att = useTodoAttachments({
    scope,
    draftKey: entityKey,
    proposalsLoaded,
    hasBoundSession,
    sending,
    onToast,
  });

  useEffect(() => {
    if (userPickedModelRef.current || !activeProposal) return;
    // A failed or reclaimed session can't be continued: the next send starts a new one, from the default.
    const over = activeProposal.status === "failed" || Boolean(activeProposal.receipt?.workspace_reclaimed_at);
    setModelSel(over ? EMPTY_RUNNER_SELECTION : proposalSelection(activeProposal));
  }, [
    activeProposal?.id,
    activeProposal?.status,
    activeProposal?.receipt?.workspace_reclaimed_at,
    activeProposal?.receipt?.runner_id,
    activeProposal?.receipt?.provider,
    activeProposal?.receipt?.model,
    activeProposal?.payload.provider,
    activeProposal?.payload.model,
    activeProposal?.payload.model_options,
  ]);

  useEffect(() => {
    let cancelled = false;
    const sync = () => {
      void loadRunnerModelsCached()
        .then((res) => { if (!cancelled) setRunnerModels(res); })
        .catch(() => {});
    };
    sync();
    const unsub = subscribeRunnerModelsInvalidated(sync);
    return () => { cancelled = true; unsub(); };
  }, []);

  const reloadQueue = useCallback(async (): Promise<SessionQueueView | null> => {
    const key = entityKeyRef.current;
    try {
      const res = await fetchSessionQueue(scope);
      if (entityKeyRef.current !== key) return null;
      const next = res.queue ?? null;
      setQueue(next);
      return next;
    } catch {
      return null;
    }
  }, [scope]);

  useEffect(() => {
    let cancelled = false;
    const key = entityKey;
    void fetchSessionQueue(scope)
      .then((res) => {
        if (!cancelled && entityKeyRef.current === key) {
          setQueue(res.queue ?? null);
        }
      })
      .catch(() => {});
    return () => { cancelled = true; };
  }, [scope, entityKey]);

  const existingRepos = useMemo(() => {
    const valid = repos.filter((r) => r.exists);
    if (!matchedRepo) return valid;
    return [matchedRepo, ...valid.filter((r) => r.path !== matchedRepo.path)];
  }, [repos, matchedRepo]);

  const visibleCustomDirs = useMemo(() => {
    const regPaths = new Set(existingRepos.map((r) => r.path));
    return customDirs.filter((r) => !regPaths.has(r.path));
  }, [customDirs, existingRepos]);

  const activeBoundRepo = useMemo<DomainRepo | null>(() => {
    if (!hasBoundSession || !activeProposal || activeProposal.payload.workspace_kind === "session_dir") {
      return null;
    }
    return existingRepos.find((r) => r.path === activeProposal.payload.repo_path)
      ?? customDirs.find((r) => r.path === activeProposal.payload.repo_path)
      ?? (activeProposal.payload.repo_path
        ? {
            name: activeProposal.payload.repo_name || activeProposal.payload.repo_path,
            path: activeProposal.payload.repo_path,
            exists: true,
            is_git: activeProposal.payload.workspace_kind === "worktree" || activeProposal.payload.workspace_kind === "repo",
            keywords: [],
            source: "proposal",
          }
        : null);
  }, [activeProposal, customDirs, existingRepos, hasBoundSession]);

  const effectiveWs: SessionWorkspaceChoice = useMemo(() => {
    if (manualWs) return manualWs;
    if (activeBoundRepo) return { kind: "repo", repo: activeBoundRepo };
    return { kind: "session_dir" };
  }, [manualWs, activeBoundRepo]);

  const defaultSelection = useMemo(
    () => taskDefaultSelection(runnerModels, workspaceTaskType(effectiveWs)),
    [runnerModels, effectiveWs],
  );

  const persistCustomDirs = useCallback((next: DomainRepo[]) => {
    const capped = next.slice(0, MAX_RECENT_CUSTOM_DIRS);
    setCustomDirs(capped);
    writeJsonStorage(customDirsStorageKey(domain), capped);
  }, [domain]);

  const removeCustomDir = useCallback((targetPath: string) => {
    const next = customDirs.filter((d) => d.path !== targetPath);
    persistCustomDirs(next);
    setManualWs((cur) => (cur?.kind === "repo" && cur.repo.path === targetPath ? null : cur));
  }, [customDirs, persistCustomDirs]);

  const handlePickLocalDirectory = useCallback(async () => {
    if (pickingDir) return;
    const key = entityKeyRef.current;
    setPickingDir(true);
    const defaultPath = effectiveWs.kind === "repo" ? effectiveWs.repo.path : undefined;
    try {
      const picked = await pickLocalDirectory(tw.pickCustomDirPrompt, defaultPath);
      if (entityKeyRef.current !== key) return;
      if (!picked.ok) {
        onToast?.(picked.error || tw.pickCustomDirFailed, { tone: "error" });
        return;
      }
      if (picked.canceled || !picked.path) return;
      const inspected = await inspectLocalDirectory(picked.path);
      if (entityKeyRef.current !== key) return;
      const repo = inspected.repo;
      const existingMatch = existingRepos.find((r) => r.path === repo.path);
      if (existingMatch) {
        setManualWs({ kind: "repo", repo: existingMatch });
        setUseWorktree(existingMatch.is_git);
      } else {
        const next = [repo, ...customDirs.filter((d) => d.path !== repo.path)];
        persistCustomDirs(next);
        setManualWs({ kind: "repo", repo });
        setUseWorktree(repo.is_git);
      }
    } catch (err) {
      if (entityKeyRef.current === key) onToast?.(errMsg(err, tw.pickCustomDirFailed), { tone: "error" });
    } finally {
      if (entityKeyRef.current === key) setPickingDir(false);
    }
  }, [customDirs, effectiveWs, existingRepos, onToast, persistCustomDirs, pickingDir, tw.pickCustomDirFailed, tw.pickCustomDirPrompt]);

  const isContinuingSameRepo = Boolean(
    hasBoundSession
    && activeBoundRepo
    && effectiveWs.kind === "repo"
    && effectiveWs.repo.path === activeBoundRepo.path,
  );
  const activeStreamBranch = (!manualWs || isContinuingSameRepo)
    ? (liveBranch.trim() || (isContinuingSameRepo ? (activeProposal?.receipt?.branch || "") : ""))
    : "";

  const workspaceSwitchedFromBound = Boolean(
    hasBoundSession && (
      (activeBoundRepo && (effectiveWs.kind === "session_dir" || effectiveWs.repo.path !== activeBoundRepo.path))
      || (!activeBoundRepo && effectiveWs.kind === "repo")
    ),
  );

  const handleTurnSettled = useCallback(() => {
    const key = entityKeyRef.current;
    onTurnSettledExtra?.();
    onChanged?.();
    const checkAutoDrain = async (attempt: number) => {
      const [freshProps, freshQueue] = await Promise.all([loadProposals(true), reloadQueue()]);
      if (entityKeyRef.current !== key) return;
      const nowActive = Boolean(freshProps?.some((p) => p.status === "executing" || p.session_active));
      if (nowActive) {
        setSessionRunning(true);
        setReloadSignal((n) => n + 1);
        return;
      }
      const hasUnpausedQueue = Boolean(freshQueue && !freshQueue.paused && freshQueue.items.length > 0);
      if (hasUnpausedQueue && attempt < 4) {
        if (drainTimerRef.current !== null) window.clearTimeout(drainTimerRef.current);
        drainTimerRef.current = window.setTimeout(() => {
          drainTimerRef.current = null;
          void checkAutoDrain(attempt + 1);
        }, 650);
      }
    };
    void checkAutoDrain(0);
  }, [loadProposals, onChanged, onTurnSettledExtra, reloadQueue]);

  const applyDispatchedProposal = useCallback((nextProposal: ActionProposal, mode: "started" | "followup", todoMoved?: boolean) => {
    setProposals((prev) => [nextProposal, ...prev.filter((p) => p.id !== nextProposal.id && p.status !== "pending_approval")]);
    setSessionRunning(true);
    setReloadSignal((n) => n + 1);
    if (todoMoved || mode === "started") onChanged?.();
  }, [onChanged]);

  const handleStop = useCallback(async () => {
    if (!activeProposal || stopping) return;
    const key = entityKeyRef.current;
    setStopping(true);
    try {
      const res = await stopTaskSession(domain, activeProposal.id);
      if (entityKeyRef.current !== key) return;
      setProposals((prev) => [res.proposal, ...prev.filter((p) => p.id !== res.proposal.id)]);
      setSessionRunning(false);
      setReloadSignal((n) => n + 1);
      void reloadQueue();
      onChanged?.();
      onToast?.(tw.stoppedToast);
    } catch (err) {
      if (entityKeyRef.current === key) onToast?.(errMsg(err, tw.stopFailed), { tone: "error" });
    } finally {
      if (entityKeyRef.current === key) setStopping(false);
    }
  }, [activeProposal, domain, onChanged, onToast, reloadQueue, stopping, tw.stopFailed, tw.stoppedToast]);

  const handleQueueRemove = useCallback(async (item: SessionQueuedTurnView, recallToInput: boolean) => {
    if (queueBusyId) return;
    const key = entityKeyRef.current;
    setQueueBusyId(item.id);
    try {
      const res = await removeSessionQueueItem(scope, item.id);
      if (recallToInput) {
        const removed = res.removed ?? item;
        if (removed.text) {
          setText((prev) => (prev.trim() ? `${prev.trim()}\n${removed.text}` : removed.text));
        }
        att.restoreQueuedInputs(removed.inputs, removed.attachment_names);
      }
      if (entityKeyRef.current !== key) return;
      setQueue(res.queue);
      if (recallToInput) requestAnimationFrame(() => inputRef.current?.focus());
    } catch (err) {
      if (entityKeyRef.current === key) {
        onToast?.(errMsg(err, tw.sendFailed), { tone: "error" });
        void reloadQueue();
      }
    } finally {
      if (entityKeyRef.current === key) setQueueBusyId(null);
    }
  }, [att, onToast, queueBusyId, reloadQueue, scope, setText, tw.sendFailed]);

  const handleQueueResume = useCallback(async () => {
    if (resumingQueue) return;
    const key = entityKeyRef.current;
    setResumingQueue(true);
    try {
      const res = await resumeSessionQueue(scope);
      if (entityKeyRef.current !== key) return;
      setQueue(res.queue);
      if (res.dispatched && res.result?.proposal) {
        const mode = res.result.mode === "started" ? "started" : "followup";
        applyDispatchedProposal(res.result.proposal, mode, res.result.todo_moved);
      }
    } catch (err) {
      if (entityKeyRef.current === key) onToast?.(errMsg(err, tw.sendFailed), { tone: "error" });
    } finally {
      if (entityKeyRef.current === key) setResumingQueue(false);
    }
  }, [applyDispatchedProposal, onToast, resumingQueue, scope, tw.sendFailed]);

  /** Sends the composer's content, or instead `suggestion` (the prediction), `again` (a failed turn) or `cardAction` (its id). */
  const submit = useCallback(async (interrupt = false, suggestion?: SessionNextInput, again?: ResendTurn, cardAction?: string) => {
    const typed = !again && !cardAction;
    const body = (again ? again.text : suggestion ? suggestion.text ?? "" : text).trim();
    if (stopping || getComposerDraft(entityKey).sending) return;
    if (cardAction ? false : again ? !body || effectiveRunning : (!body && !att.hasUserUploads) || att.uploading) return;
    if (effectiveRunning && !activeProposal) return;
    const key = entityKey;
    updateComposerDraft(key, () => ({ sending: true }));
    try {
      const canReuse = Boolean(
        activeProposal
        && activeProposal.status === "executed"
        && !activeProposal.receipt?.workspace_reclaimed_at,
      );
      const passWorkspace = Boolean(scope.todoId) && (!canReuse || workspaceSwitchedFromBound);

      const res = await sendSessionMessage({
        scope,
        ...(cardAction ? { card_action: cardAction } : { message: body }),
        ...(suggestion ? { suggestion: true } : {}),
        ...(interrupt ? { interrupt: true } : {}),
        ...(passWorkspace && effectiveWs.kind === "repo"
          ? { repo: effectiveWs.repo.path, use_worktree: effectiveWs.repo.is_git && useWorktree }
          : passWorkspace
            ? { workspace_kind: "session_dir" as const }
            : {}),
        ...modelSendFields(modelSel, userPickedModelRef.current, canReuse),
        ...(typed ? att.buildPayloadFields() : again ? resendInputFields(again, canReuse) : {}),
      });
      if (typed) clearComposerDraft(key, text);
      if (!mountedRef.current || entityKeyRef.current !== key) {
        onChanged?.();
        return;
      }
      userPickedModelRef.current = false;
      setManualWs(null);
      sentNextRef.current = nextInput;
      setReportedNext(null);
      if (typed) att.clearNotes();
      if (res.queue) setQueue(res.queue);
      if (res.mode === "queued") {
        onToast?.(tw.queuedToast);
      } else if (res.proposal) {
        // Show what the send resolved to, also when it equals the previous model.
        setModelSel(proposalSelection(res.proposal));
        applyDispatchedProposal(res.proposal, res.mode, res.todo_moved);
      }
      const ww = res.workspace_warning;
      if (ww) {
        const [todoLabel, repoLabel] = [domains.labelOf(ww.todo_domain), domains.labelOf(ww.repo_workspace)];
        onToast?.(ww.code === "cross_strict" ? tw.crossWorkspaceRepo(todoLabel, repoLabel)
          : ww.code === "pool_to_strict" ? tw.poolRepoInWorkspace(todoLabel, repoLabel)
          : ww.code === "owner_unknown" ? tw.unknownRepoWorkspace
          : tw.ambiguousRepoWorkspace, { tone: "warning" });
      }
    } catch (err) {
      // The text and attachments are still in this to-do's draft, also when another one is open by now.
      onToast?.(errMsg(err, tw.sendFailed), { tone: "error" });
    } finally {
      updateComposerDraft(key, () => ({ sending: false }));
    }
  }, [
    activeProposal,
    applyDispatchedProposal,
    att,
    domains,
    effectiveRunning,
    effectiveWs,
    entityKey,
    modelSel,
    nextInput,
    onChanged,
    onToast,
    scope,
    stopping,
    text,
    tw,
    useWorktree,
    workspaceSwitchedFromBound,
  ]);

  /** Sends the predicted next input unchanged, the same way as a typed message. */
  const sendSuggestion = useCallback(() => {
    if (nextInput?.text && nextInput !== sentNextRef.current) void submit(false, nextInput);
  }, [nextInput, submit]);

  const resend = useCallback((turn: ResendTurn) => { void submit(false, undefined, turn); }, [submit]);

  /** Starts an action of the to-do's card; what is typed in the composer stays there. */
  const sendCardAction = useCallback((id: string) => submit(false, undefined, undefined, id), [submit]);

  const pickModel = useCallback((next: RunnerModelSelection) => {
    userPickedModelRef.current = true;
    setModelSel(next);
  }, []);

  const draftReply = useReplyDraft(setText, inputRef);

  return {
    entityKey,
    /** The working directory belongs to the session and cannot be picked. */
    workspaceFixed: !scope.todoId,
    inputRef,
    sessionProposals,
    activeProposal,
    proposalsLoaded,
    effectiveRunning,
    hasBoundSession,
    reloadSignal,
    setSessionRunning,
    setLiveBranch,
    handleTurnSettled,
    text,
    setText,
    draftReply,
    sending,
    stopping,
    att,
    existingRepos,
    visibleCustomDirs,
    matchedRepo,
    activeBoundRepo,
    effectiveWs,
    setManualWs,
    pickingDir,
    useWorktree,
    setUseWorktree,
    handlePickLocalDirectory,
    removeCustomDir,
    activeStreamBranch,
    runnerModels,
    defaultSelection,
    modelSel,
    pickModel,
    queue,
    queueBusyId,
    resumingQueue,
    nextInput,
    reportNextInput,
    submit,
    sendSuggestion,
    resend,
    sendCardAction,
    handleStop,
    handleQueueRemove,
    handleQueueResume,
  };
}

export type AgentSessionController = ReturnType<typeof useAgentSession>;
