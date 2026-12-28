import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ApiError, fetchProposals, fetchSessionQueue, inspectLocalDirectory, moveSessionQueueItem, removeSessionQueueItem,
  resumeSessionQueue, sendSessionMessage, sendSessionQueueItemNow, stopTaskSession, updateSessionQueueItem,
} from "../../api";
import { useDomains } from "../../domains";
import { tr, useT } from "../../i18n";
import { pickLocalDirectory } from "../../notesApi";
import type { SessionNextInput } from "../../sessionDetailTypes";
import type {
  ActionProposal, DomainId, DomainRepo, RunnerModelsResponse,
  SessionQueueView, TaskType,
} from "../../types";
import { errMsg, readJsonStorage, writeJsonStorage } from "../../utils/common";
import type { SessionScope } from "../../utils/sessionScope";
import type { ToastFn } from "../../utils/useTodoActions";
import {
  EMPTY_RUNNER_SELECTION, isEmptySelection, loadRunnerModelsCached,
  subscribeRunnerModelsInvalidated, taskDefaultSelection, type RunnerModelSelection,
} from "../RunnerModelPicker";
import { focusEnd } from "../composer/focusEnd";
import { isQueuedEditGone, type EditTarget } from "../composer/messageEdit";
import type { SendAction } from "../composer/sendAction";
import { runnerTakesSteer } from "../composer/steerMode";
import { useReplyDraft } from "../html-view/useReplyDraft";
import { queuedInputRefs, toComposerAttachment, toParam, useTodoAttachments } from "../todo-workbench/useTodoAttachments";
import {
  clearComposerDraft, closeComposerEdit, dropComposerEdit, dropSentAttachments, getComposerDraft, openComposerEdit, updateComposerDraft,
  useComposerDraft,
} from "./composerDrafts";
import type { EditableTurn, ResendTurn, SessionWorkspaceChoice, TurnRef } from "./sessionTypes";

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

/** The prediction, a failed turn, or the id of an action on the to-do's card. */
type ReadyMessage = { suggestion: SessionNextInput } | { again: ResendTurn } | { cardAction: string };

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

  const { text, sending, edit } = useComposerDraft(entityKey);
  const [cutTurn, setCutTurn] = useState<TurnRef | null>(null);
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
    setCutTurn(null);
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

  /** The message being changed was sent or removed meanwhile. */
  const editTargetSent = useCallback((key: string) => {
    const t = tr().ask.edit;
    onToast?.(dropComposerEdit(key) ? t.sentMeanwhileKept : t.sentMeanwhile, { tone: "warning" });
  }, [onToast]);
  const showQueue = useCallback((next: SessionQueueView | null) => {
    setQueue(next);
    const draft = getComposerDraft(entityKeyRef.current);
    if (!draft.sending && isQueuedEditGone(draft.edit, (next?.items ?? []).map((x) => x.id))) editTargetSent(entityKeyRef.current);
  }, [editTargetSent]);

  const reloadQueue = useCallback(async (): Promise<SessionQueueView | null> => {
    const key = entityKeyRef.current;
    try {
      const res = await fetchSessionQueue(scope);
      if (entityKeyRef.current !== key) return null;
      const next = res.queue ?? null;
      showQueue(next);
      return next;
    } catch {
      return null;
    }
  }, [scope, showQueue]);

  useEffect(() => {
    let cancelled = false;
    const key = entityKey;
    void fetchSessionQueue(scope)
      .then((res) => {
        if (!cancelled && entityKeyRef.current === key) {
          showQueue(res.queue ?? null);
        }
      })
      .catch(() => {});
    return () => { cancelled = true; };
  }, [scope, entityKey, showQueue]);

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

  const applyDispatchedProposal = useCallback((nextProposal: ActionProposal, mode: "started" | "followup", todoMoved?: boolean, replaced?: string) => {
    setProposals((prev) => [nextProposal, ...prev.filter((p) => p.id !== nextProposal.id && p.id !== replaced && p.status !== "pending_approval")]);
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

  /** One request about a queued message; its answer is the new queue. */
  const queueRequest = useCallback(async <R extends { queue?: SessionQueueView }>(id: string, request: () => Promise<R>, failed: string): Promise<R | null> => {
    const key = entityKeyRef.current;
    setQueueBusyId(id);
    try {
      const res = await request();
      if (entityKeyRef.current !== key) return null;
      if (res.queue) showQueue(res.queue);
      return res;
    } catch (err) {
      if (entityKeyRef.current === key) {
        onToast?.(errMsg(err, failed), { tone: "error" });
        void reloadQueue();
      }
      return null;
    } finally {
      if (entityKeyRef.current === key) setQueueBusyId(null);
    }
  }, [onToast, reloadQueue, showQueue]);

  const removeQueued = useCallback((id: string) => {
    void queueRequest(id, () => removeSessionQueueItem(scope, id), tr().ask.ctl.deleteQueuedFailed);
  }, [queueRequest, scope]);
  const moveQueued = useCallback((id: string, to: number) => {
    void queueRequest(id, () => moveSessionQueueItem(scope, id, to), tr().ask.ctl.moveQueuedFailed);
  }, [queueRequest, scope]);
  const sendQueuedNow = useCallback(async (id: string) => {
    const res = await queueRequest(id, () => sendSessionQueueItemNow(scope, id), tr().ask.ctl.sendQueuedFailed);
    if (res && !res.queue) void reloadQueue();
    if (res?.proposal) applyDispatchedProposal(res.proposal, res.mode === "started" ? "started" : "followup", res.todo_moved);
  }, [applyDispatchedProposal, queueRequest, reloadQueue, scope]);

  const handleQueueResume = useCallback(async () => {
    if (resumingQueue) return;
    const key = entityKeyRef.current;
    setResumingQueue(true);
    try {
      const res = await resumeSessionQueue(scope);
      if (entityKeyRef.current !== key) return;
      showQueue(res.queue);
      if (res.dispatched && res.result?.proposal) {
        const mode = res.result.mode === "started" ? "started" : "followup";
        applyDispatchedProposal(res.result.proposal, mode, res.result.todo_moved);
      }
    } catch (err) {
      if (entityKeyRef.current === key) onToast?.(errMsg(err, tw.sendFailed), { tone: "error" });
    } finally {
      if (entityKeyRef.current === key) setResumingQueue(false);
    }
  }, [applyDispatchedProposal, onToast, resumingQueue, scope, showQueue, tw.sendFailed]);

  const openEdit = useCallback((target: EditTarget, message: string, inputs: ResendTurn["inputs"]): boolean => {
    if (sending || stopping) return false;
    if (att.uploading) { onToast?.(tw.attachUploading, { tone: "warning" }); return false; }
    openComposerEdit(entityKey, target, { text: message, attachments: inputs.map((ref) => toComposerAttachment({ ...ref, auto: false })) });
    focusEnd(inputRef);
    return true;
  }, [att.uploading, entityKey, onToast, sending, stopping, tw.attachUploading]);

  const editQueued = useCallback((id: string): boolean => {
    const item = queue?.items.find((x) => x.id === id);
    return item !== undefined && !item.steering && openEdit({ kind: "queued", id }, item.text, queuedInputRefs(item.inputs, item.attachment_names));
  }, [openEdit, queue]);
  const editLastQueued = useCallback((): boolean => {
    const last = queue?.items.at(-1);
    return !edit && last !== undefined && editQueued(last.id);
  }, [edit, editQueued, queue]);
  const editTurn = useCallback((t: EditableTurn) => {
    openEdit({ kind: "sent", id: t.proposalId, place: t.turn, at: t.at, keepsWork: t.keepsWork }, t.text, t.inputs);
  }, [openEdit]);
  const cancelEdit = useCallback(() => {
    if (!getComposerDraft(entityKey).sending) closeComposerEdit(entityKey);
  }, [entityKey]);

  /** The conversation after a message went out. */
  const showSent = useCallback((res: Awaited<ReturnType<typeof sendSessionMessage>>, replaced?: string) => {
    userPickedModelRef.current = false;
    setManualWs(null);
    sentNextRef.current = nextInput;
    setReportedNext(null);
    if (res.queue) showQueue(res.queue);
    if ((res.mode === "started" || res.mode === "followup") && res.proposal) {
      // Show what the send resolved to, also when it equals the previous model.
      setModelSel(proposalSelection(res.proposal));
      applyDispatchedProposal(res.proposal, res.mode, res.todo_moved, replaced);
    }
  }, [applyDispatchedProposal, nextInput, showQueue]);

  /** Saves a queued message in its place, or sends a changed message again in place of its turn. */
  const submitEdit = useCallback(async () => {
    const key = entityKey, body = text.trim(), inputs = att.shownInputs();
    if (!edit || stopping || getComposerDraft(key).sending || att.uploading || (!body && !inputs.length)) return;
    const { target } = edit;
    if (target.kind === "sent" && effectiveRunning) { onToast?.(tr().ask.edit.waitsForReply, { tone: "warning" }); return; }
    const model = userPickedModelRef.current ? modelSendFields(modelSel, true, true) : {};
    const here = () => mountedRef.current && entityKeyRef.current === key;
    updateComposerDraft(key, () => ({ sending: true }));
    try {
      if (target.kind === "queued") {
        const res = await updateSessionQueueItem({ scope, id: target.id, message: body, inputs, ...model });
        closeComposerEdit(key);
        if (here()) showQueue(res.queue);
        return;
      }
      setCutTurn({ proposalId: target.id, turn: target.place });
      const res = await sendSessionMessage({ scope, message: body, rewind_turn: target.place, inputs, ...model });
      closeComposerEdit(key);
      if (here()) showSent(res, res.proposal && res.proposal.id !== target.id ? target.id : undefined); else onChanged?.();
    } catch (err) {
      const code = err instanceof ApiError ? err.code : undefined;
      if (here()) setCutTurn(null);
      if (target.kind === "queued" && code === "not_found") {
        editTargetSent(key);
        void reloadQueue();
        return;
      }
      onToast?.(errMsg(err, tw.sendFailed), { tone: "error" });
      if (code === "rewind_conflict" || code === "rewind_unsupported") {
        // This message can no longer be replaced; what was written stays in the box.
        dropComposerEdit(key);
        if (here()) setReloadSignal((n) => n + 1);
      }
    } finally {
      updateComposerDraft(key, () => ({ sending: false }));
    }
  }, [
    att, edit, editTargetSent, effectiveRunning, entityKey, modelSel, onChanged, onToast, reloadQueue, scope, showQueue, showSent, stopping, text, tw.sendFailed,
  ]);

  /** Sends what is in the message box, or `instead` of it something that is ready to go. */
  const submit = useCallback(async (action?: SendAction, instead?: ReadyMessage) => {
    const { suggestion, again, cardAction }: { suggestion?: SessionNextInput; again?: ResendTurn; cardAction?: string } = instead ?? {};
    const typed = !again && !cardAction;
    // While a message is being changed, the files in the box are its own.
    const withFiles = typed || (Boolean(cardAction) && !edit);
    if (edit && typed && !suggestion) { await submitEdit(); return; }
    const body = (again ? again.text : suggestion ? suggestion.text ?? "" : text).trim();
    if (stopping || getComposerDraft(entityKey).sending) return;
    if (again && (!body || effectiveRunning)) return;
    if (typed && !body && !att.hasUserUploads) return;
    if (withFiles && att.uploading) {
      if (cardAction) onToast?.(tw.attachUploading, { tone: "warning" });
      return;
    }
    if (effectiveRunning && !activeProposal) return;
    const key = entityKey;
    const files = new Set(att.attachments.map((a) => a.key));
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
        ...(action === "interrupt" && { interrupt: true }),
        ...(action === "steer" && { steer: true }),
        ...(passWorkspace && effectiveWs.kind === "repo"
          ? { repo: effectiveWs.repo.path, use_worktree: effectiveWs.repo.is_git && useWorktree }
          : passWorkspace
            ? { workspace_kind: "session_dir" as const }
            : {}),
        ...modelSendFields(modelSel, userPickedModelRef.current, canReuse),
        ...(withFiles ? att.buildPayloadFields() : again ? resendInputFields(again, canReuse) : {}),
      });
      if (typed) clearComposerDraft(key, text);
      else if (withFiles) dropSentAttachments(key, files);
      if (!mountedRef.current || entityKeyRef.current !== key) {
        onChanged?.();
        return;
      }
      showSent(res);
      if (withFiles) att.clearNotes();
      if (res.steer_refused) {
        const reasons: Record<string, string> = { release: tw.steerRefused.release, new_settings: tw.steerRefused.settings };
        onToast?.(reasons[res.steer_refused] ?? tr().ask.ctl.steerQueued, { tone: "warning" });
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
    att,
    domains,
    effectiveRunning,
    effectiveWs,
    edit,
    entityKey,
    modelSel,
    onChanged,
    onToast,
    scope,
    showSent,
    stopping,
    submitEdit,
    text,
    tw,
    useWorktree,
    workspaceSwitchedFromBound,
  ]);

  /** Sends the predicted next input unchanged, the same way as a typed message. */
  const sendSuggestion = useCallback(() => {
    if (nextInput?.text && nextInput !== sentNextRef.current) void submit(undefined, { suggestion: nextInput });
  }, [nextInput, submit]);

  const resend = useCallback((turn: ResendTurn) => { void submit(undefined, { again: turn }); }, [submit]);

  /** Starts an action of the to-do's card; what is typed in the composer stays there. */
  const sendCardAction = useCallback((id: string) => submit(undefined, { cardAction: id }), [submit]);

  const pickModel = useCallback((next: RunnerModelSelection) => {
    userPickedModelRef.current = true;
    setModelSel(next);
  }, []);

  const draftReply = useReplyDraft(setText, inputRef);
  const editedTurn = useMemo<TurnRef | null>(
    () => (edit?.target.kind === "sent" ? { proposalId: edit.target.id, turn: edit.target.place } : null),
    [edit],
  );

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
    /** The running reply can take messages. */
    takesSteer: effectiveRunning && runnerTakesSteer(activeProposal?.receipt?.runner_id),
    reloadQueue,
    sendSuggestion,
    resend,
    sendCardAction,
    handleStop,
    handleQueueResume,
    removeQueued,
    moveQueued,
    sendQueuedNow,
    /** The message that is being changed in the message box. */
    edit: edit?.target,
    editQueued,
    editLastQueued,
    editTurn,
    cancelEdit,
    /** The session whose sent messages can be changed. */
    editableProposalId: activeProposal && !activeProposal.receipt?.workspace_reclaimed_at ? activeProposal.id : undefined,
    editedTurn,
    cutTurn,
  };
}

export type AgentSessionController = ReturnType<typeof useAgentSession>;
