import { useCallback, useRef } from "react";
import {
  attachAskZeno, cancelAskZeno, isMissingRoute, steerAskZeno, streamAskZeno,
} from "../../api";
import { domainsConfigChanged } from "../../configBus";
import { unwrapToolCall } from "../../legacy";
import { isToolResultFailed } from "../../utils/sourceSetup";
import type {
  ChatActiveRun, ChatEnginePref, ChatEngines, ChatSteerResult, ChatSteerStatus,
  ChatStoredUser, ChatStreamFrame, DomainId, DomainScope,
} from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import {
  MAIN_SESSION_ID, RECONNECT_DELAYS,
  abortError, abortedTurn, askCtlText, cutFrom, finalizeTurn, isAbort, mergeSpawns, newRun,
  runUserPatch, sleep, toBubbleAttachment, upsertById, upsertThought, upsertToolCall,
  type AskMessage, type AskPermission, type AskSteer, type RunState, type RunSteer,
  type RunSteers, type SendOptions, type SendOutcome,
} from "./askModelHelpers";
import { toAskAttachments, type AskAttachment, type ReadyAttachment } from "./chatAttachments";
import { extractChoice } from "./choice";
import { enginePrefBody, resolveEnginePref } from "./enginePref";

export function useAskStreamRunner({
  sessionIdRef, activeDomain, todoId, sessionPrefRef, enginesRef, setEngines, setSessionId,
  setIsNewDraft, isNewDraftRef, setSessionDomain, setMessages, messagesRef, setStreaming,
  mountedRef, abortRef, activeRunRef, runSessionRef, runSteersRef, liveIdsRef,
  reloadAfterRunRef, pendingCancelRef, cancelledRunIdsRef, activeSupportedRef,
  loadSessionRef, checkActiveRef, refreshSessions, refreshQueue, getActiveRun,
  afterRunEnded, queueMessage, restoreAttachments, returnToComposer, onToast,
}: {
  sessionIdRef: React.MutableRefObject<string | undefined>;
  activeDomain: DomainScope;
  todoId: string | undefined;
  sessionPrefRef: React.MutableRefObject<ChatEnginePref | null | undefined>;
  enginesRef: React.MutableRefObject<ChatEngines | null>;
  setEngines: React.Dispatch<React.SetStateAction<ChatEngines | null>>;
  setSessionId: React.Dispatch<React.SetStateAction<string | undefined>>;
  setIsNewDraft: React.Dispatch<React.SetStateAction<boolean>>;
  isNewDraftRef: React.MutableRefObject<boolean>;
  setSessionDomain: React.Dispatch<React.SetStateAction<DomainScope>>;
  setMessages: React.Dispatch<React.SetStateAction<AskMessage[]>>;
  messagesRef: React.MutableRefObject<AskMessage[]>;
  setStreaming: React.Dispatch<React.SetStateAction<boolean>>;
  mountedRef: React.MutableRefObject<boolean>;
  abortRef: React.MutableRefObject<AbortController | null>;
  activeRunRef: React.MutableRefObject<RunState | null>;
  runSessionRef: React.MutableRefObject<string | undefined>;
  runSteersRef: React.MutableRefObject<RunSteers | null>;
  liveIdsRef: React.MutableRefObject<Set<string>>;
  reloadAfterRunRef: React.MutableRefObject<boolean>;
  pendingCancelRef: React.MutableRefObject<Promise<boolean> | null>;
  cancelledRunIdsRef: React.MutableRefObject<Set<string>>;
  activeSupportedRef: React.MutableRefObject<boolean>;
  loadSessionRef: React.MutableRefObject<(id: string, opts?: { attach?: boolean }) => Promise<void>>;
  checkActiveRef: React.MutableRefObject<(sid?: string) => Promise<void>>;
  refreshSessions: () => Promise<unknown>;
  refreshQueue: (sid?: string) => Promise<unknown>;
  getActiveRun: (sid?: string) => Promise<ChatActiveRun | null>;
  afterRunEnded: (targetSid: string) => Promise<void>;
  queueMessage: (text: string, items: ReadyAttachment[]) => Promise<boolean>;
  restoreAttachments: (items: ReadyAttachment[]) => void;
  returnToComposer: (text: string, items: ReadyAttachment[]) => void;
  onToast: ToastFn;
}) {
  const msgSeqRef = useRef(1);
  const steerSeqRef = useRef(1);
  const checkingActiveRef = useRef<string | null>(null);

  const patchSteer = useCallback((asstId: string, key: string, next: AskSteer | null) => setMessages((prev) => prev.map((m) => (m.id !== asstId ? m : {
    ...m, steers: next ? (m.steers ?? []).map((s) => (s.key === key ? next : s)) : (m.steers ?? []).filter((s) => s.key !== key),
  }))), [setMessages]);

  const resolveSteer = useCallback((run: RunSteers, steer: RunSteer, status: ChatSteerStatus | "queue", at?: number, note?: string) => {
    if (steer.state === "settled") return;
    if (status === "delivered") {
      steer.state = "delivered";
      patchSteer(run.asstId, steer.key, { key: steer.key, text: steer.text, status: "delivered", at: at ?? 0 });
      return;
    }
    if (steer.state === "delivered") return;
    steer.state = "settled";
    patchSteer(run.asstId, steer.key, null);
    if (steer.fromQueue) { void refreshQueue(); return; }
    if (status === "dropped") {
      returnToComposer(steer.text, []);
      onToast(note ?? askCtlText().steerUndelivered, { tone: "warning" });
      return;
    }
    void queueMessage(steer.text, []).then((ok) => {
      if (ok && (note || status === "deferred")) onToast(note ?? askCtlText().steerDeferred);
    });
  }, [onToast, patchSteer, queueMessage, refreshQueue, returnToComposer]);

  const applySteerEvent = useCallback((run: RunSteers, id: string, status: ChatSteerStatus, at?: number) => {
    const steer = run.list.find((s) => s.id === id);
    if (!steer) { run.early.set(id, { status, at }); return; }
    resolveSteer(run, steer, status, at);
  }, [resolveSteer]);

  const replyNeedsOwner = useCallback((asstId: string) => {
    const m = messagesRef.current.find((x) => x.id === asstId);
    if (!m) return false;
    return Boolean(m.drafts?.length || m.permissions?.some((p) => p.status === "pending" || p.status === "deciding")
      || extractChoice(m.content, false).choices.length);
  }, [messagesRef]);

  const applyFrame = useCallback((run: RunState, ev: ChatStreamFrame, giveBack: (code?: string) => void) => {
    if (run.detached) return;
    if (ev.seq !== undefined) {
      if (ev.seq <= run.lastSeq) return;
      run.lastSeq = ev.seq;
    }
    const patchAsst = (fn: (cur: AskMessage) => AskMessage) => setMessages((prev) => prev.map((m) => (m.id === run.asstId ? fn(m) : m)));
    const steers = run.steers;
    const adoptStoredUser = ({ user_seq: seq, user_at: at, user_editable }: ChatStoredUser) => {
      if (seq) setMessages((prev) => prev.map((m) => (m.id === run.userId ? { ...m, seq, ...(user_editable && at ? { at, editable: true } : {}) } : m)));
    };
    // The turn bound this overview topic to a strict workspace: follow it (later turns run there) and say so once.
    const adoptBoundDomain = (d: { bound_domain?: DomainId; bound_domain_label?: string }) => {
      if (!d.bound_domain || run.session === MAIN_SESSION_ID) return;
      setSessionDomain(d.bound_domain);
      patchAsst((cur) => ({ ...cur, runDomain: d.bound_domain }));
      if (!run.attached) onToast(askCtlText().topicBoundToWorkspace(d.bound_domain_label || d.bound_domain));
    };
    switch (ev.event) {
      case "run_started": {
        if (ev.data.session_id) run.session = ev.data.session_id;
        if (ev.data.run_id) run.runId = ev.data.run_id;
        if (abortRef.current === run.ctrl) runSessionRef.current = run.session;
        const { origin, domain } = ev.data;
        if (domain) patchAsst((cur) => ({ ...cur, runDomain: domain }));
        const userPatch = runUserPatch(ev.data.user);
        if (origin || userPatch.role) setMessages((prev) => prev.map((m) => (m.id === run.userId ? { ...m, ...(origin ? { origin } : {}), ...userPatch } : m)));
        void refreshSessions();
        break;
      }
      case "meta": {
        run.accepted = true;
        run.session = ev.data.session_id;
        if (abortRef.current === run.ctrl) runSessionRef.current = ev.data.session_id;
        setSessionId(ev.data.session_id);
        setIsNewDraft(false); isNewDraftRef.current = false;
        if (ev.data.domain && ev.data.session_id !== MAIN_SESSION_ID) setSessionDomain(ev.data.domain);
        if (ev.data.engine_notice && !run.attached) onToast(ev.data.engine_notice);
        const mp = ev.data.chat_permission_mode;
        if (mp && enginesRef.current?.chat_permission_mode !== mp) {
          setEngines((prev) => { if (!prev || prev.chat_permission_mode === mp) return prev; const n = { ...prev, chat_permission_mode: mp }; enginesRef.current = n; return n; });
        }
        patchAsst((cur) => ({ ...cur, engine: ev.data.engine, model: ev.data.model, chatPermissionMode: mp ?? cur.chatPermissionMode, runDomain: ev.data.domain ?? cur.runDomain }));
        void refreshSessions();
        break;
      }
      case "spawn": {
        const { run_id, ...item } = ev.data;
        patchAsst((cur) => ({ ...cur, runId: run_id || cur.runId, spawns: mergeSpawns(cur.spawns, [item]) }));
        void refreshSessions();
        break;
      }
      case "tool": {
        if (ev.data.id && ev.data.name) {
          (run.toolMeta ??= new Map()).set(ev.data.id, { name: ev.data.name, arguments: ev.data.arguments });
        }
        patchAsst((cur) => ({ ...cur, toolCalls: upsertToolCall(cur.toolCalls ?? [], ev.data) }));
        if (ev.data.status !== "running" && ev.data.ok !== false && !isToolResultFailed(ev.data.summary)) {
          const prev = ev.data.id ? run.toolMeta?.get(ev.data.id) : undefined;
          const { bare } = unwrapToolCall(ev.data.name || prev?.name || "", ev.data.arguments ?? prev?.arguments);
          if (bare === "configure_domains" || bare === "configure_source" || bare === "test_source") {
            domainsConfigChanged.emit("ask");
          }
        }
        break;
      }
      case "thinking":
        patchAsst((cur) => ({ ...cur, thoughts: upsertThought(cur.thoughts, ev.data) }));
        break;
      case "permission_request": {
        const req: AskPermission = { ...ev.data, expiresAt: Date.now() + (ev.data.expires_in_seconds || 300) * 1000, status: "pending" };
        patchAsst((cur) => ({ ...cur, permissions: [...(cur.permissions ?? []).filter((p) => p.request_id !== req.request_id), req] }));
        break;
      }
      case "permission_resolved":
        patchAsst((cur) => ({ ...cur, permissions: (cur.permissions ?? []).map((p) => (p.request_id === ev.data.request_id ? { ...p, status: ev.data.decision } : p)) }));
        break;
      case "draft": patchAsst((cur) => ({ ...cur, drafts: upsertById(cur.drafts, [ev.data]) })); break;
      case "delta": patchAsst((cur) => ({ ...cur, content: cur.content + ev.data.text })); break;
      case "steer": applySteerEvent(steers, ev.data.steer_id, ev.data.status, ev.data.steer_at); break;
      case "done": {
        run.completed = true;
        adoptBoundDomain(ev.data);
        adoptStoredUser(ev.data);
        const foreign: AskSteer[] = [];
        for (const d of ev.data.steers ?? []) {
          if (steers.list.some((s) => s.id === d.steer_id)) applySteerEvent(steers, d.steer_id, "delivered", d.steer_at);
          else foreign.push({ key: `steer-${run.asstId}-${d.steer_id}`, text: d.text, status: "delivered", at: d.steer_at });
        }
        run.outcome = ev.data.cancelled ? "cancelled" : "done";
        if (ev.data.session_id) { run.session = ev.data.session_id; setSessionId(ev.data.session_id); }
        const stored = ev.data.session_id ? toAskAttachments(ev.data.session_id, ev.data.user_attachments) : undefined;
        if (stored) setMessages((prev) => prev.map((m) => (m.id === run.userId ? { ...m, attachments: stored } : m)));
        patchAsst((cur) => finalizeTurn(cur, {
          status: "done",
          content: typeof ev.data.full_text === "string" ? ev.data.full_text : cur.content,
          engine: ev.data.engine, model: ev.data.model, durationSeconds: ev.data.duration_seconds, usage: ev.data.usage,
          images: ev.data.images?.length ? ev.data.images : cur.images,
          thoughts: ev.data.thoughts?.length ? ev.data.thoughts : cur.thoughts,
          drafts: ev.data.drafts?.length ? upsertById(cur.drafts, ev.data.drafts) : cur.drafts,
          steers: foreign.length ? [...(cur.steers ?? []).filter((s) => !foreign.some((f) => f.key === s.key)), ...foreign] : cur.steers,
          runId: ev.data.run_id ?? cur.runId, spawns: mergeSpawns(cur.spawns, ev.data.spawns),
        }, "complete"));
        break;
      }
      case "error": {
        run.completed = true;
        adoptBoundDomain(ev.data);
        if (ev.data.code === "no_active_run") { run.noActiveRun = true; break; }
        if (ev.data.persisted) run.accepted = true;
        adoptStoredUser(ev.data);
        const busy = ev.data.code === "session_busy";
        if (busy) run.busy = true;
        const errorText = busy ? askCtlText().sessionBusy : ev.data.error?.trim() || askCtlText().emptyReply;
        patchAsst((cur) => finalizeTurn(cur, {
          status: "error", errorText, errorCode: ev.data.code, busySessionId: busy ? run.session : undefined, images: ev.data.images?.length ? ev.data.images : cur.images, runId: ev.data.run_id ?? cur.runId, spawns: mergeSpawns(cur.spawns, ev.data.spawns),
        }, "interrupted"));
        giveBack(ev.data.code);
        onToast(errorText, { tone: "error" });
        break;
      }
    }
  }, [abortRef, applySteerEvent, enginesRef, isNewDraftRef, onToast, refreshSessions, runSessionRef, setEngines, setIsNewDraft, setMessages, setSessionDomain, setSessionId]);

  const pumpRun = useCallback(async (run: RunState, open: (onEvent: (ev: ChatStreamFrame) => void) => Promise<void>, giveBack: (code?: string) => void) => {
    const onEvent = (ev: ChatStreamFrame) => applyFrame(run, ev, giveBack);
    let opener = open, attempt = 0, reattaching = false;
    for (;;) {
      const before = run.lastSeq;
      try {
        await opener(onEvent);
      } catch (err) {
        if (run.ctrl.signal.aborted) throw abortError();
        if (reattaching ? isMissingRoute(err) : run.lastSeq === 0) {
          if (!reattaching) throw err;
          return;
        }
      }
      if (run.ctrl.signal.aborted) throw abortError();
      if (run.completed || run.lastSeq === 0) return;
      if (run.lastSeq > before) attempt = 0;
      if (attempt >= RECONNECT_DELAYS.length) return;
      await sleep(RECONNECT_DELAYS[attempt++]);
      if (run.ctrl.signal.aborted) throw abortError();
      reattaching = true;
      opener = (cb) => attachAskZeno(run.session, run.lastSeq, cb, run.ctrl.signal);
    }
  }, [applyFrame]);

  const finishRun = useCallback((run: RunState) => {
    liveIdsRef.current.delete(run.userId); liveIdsRef.current.delete(run.asstId);
    if (run.detached) {
      if (mountedRef.current) void refreshSessions();
      return;
    }
    const current = abortRef.current === run.ctrl;
    if (current) { activeRunRef.current = null; abortRef.current = null; runSessionRef.current = undefined; setStreaming(false); }
    run.steers.finished = true;
    for (const st of run.steers.list) if (st.state === "pending") resolveSteer(run.steers, st, "dropped");
    if (!current || !mountedRef.current) return;
    const reload = run.noActiveRun || reloadAfterRunRef.current || (run.attached && run.completed);
    reloadAfterRunRef.current = false;
    if (reload) void loadSessionRef.current(run.session, { attach: false });
    if (run.busy) void checkActiveRef.current(run.session);
    void afterRunEnded(run.session);
    void refreshSessions();
  }, [abortRef, activeRunRef, afterRunEnded, checkActiveRef, liveIdsRef, loadSessionRef, mountedRef, refreshSessions, reloadAfterRunRef, resolveSteer, runSessionRef, setStreaming]);

  const sendMessage = useCallback(async (rawText: string, opts?: SendOptions): Promise<SendOutcome> => {
    const text = rawText.trim(), items = opts?.attachments ?? [];
    if (!text && !items.length) return "skipped";
    const prefBody = enginePrefBody(resolveEnginePref(sessionPrefRef.current, enginesRef.current));
    if (pendingCancelRef.current) await pendingCancelRef.current;
    const targetSid = opts?.sessionIdOverride ?? sessionIdRef.current ?? MAIN_SESSION_ID;
    const targetDomain = opts?.domainOverride ?? activeDomain;
    const targetTodoId = opts && "todoIdOverride" in opts ? opts.todoIdOverride : todoId;

    if (abortRef.current && runSessionRef.current === targetSid) {
      const runId = activeRunRef.current?.runId;
      if (runId) cancelledRunIdsRef.current.add(runId);
      await cancelAskZeno(targetSid, "replace");
    }
    if (activeRunRef.current && activeRunRef.current.session !== targetSid) activeRunRef.current.detached = true;
    abortRef.current?.abort();

    const ctrl = new AbortController();
    abortRef.current = ctrl;
    runSessionRef.current = targetSid;
    setSessionId(targetSid); sessionIdRef.current = targetSid;
    setIsNewDraft(false); isNewDraftRef.current = false;

    const seq = msgSeqRef.current++, nowIso = new Date().toISOString(), asstId = `asst-${seq}`, userId = `user-${seq}`;
    const localAttachments: AskAttachment[] | undefined = items.length ? items.map((a) => toBubbleAttachment(targetSid, a)) : undefined;
    const rewind = opts?.rewind, before = messagesRef.current;
    setMessages((prev) => [
      ...(rewind ? cutFrom(prev, rewind.id) : prev).map((m) => (m.busySessionId ? { ...m, busySessionId: undefined } : m)),
      { id: userId, role: "user", content: text, at: nowIso, attachments: localAttachments, status: "done" },
      { id: asstId, role: "assistant", content: "", at: nowIso, toolCalls: [], status: "running" },
    ]);
    setStreaming(true);

    const patchAsst = (fn: (cur: AskMessage) => AskMessage) => setMessages((prev) => prev.map((m) => (m.id === asstId ? fn(m) : m)));
    const run = newRun(ctrl, asstId, userId, targetSid, false);
    activeRunRef.current = run;
    runSteersRef.current = run.steers;
    liveIdsRef.current.add(userId); liveIdsRef.current.add(asstId);
    const giveBack = (code?: string) => {
      if (run.accepted || run.detached) return;
      if (rewind) {
        setMessages(before);
        if (code) reloadAfterRunRef.current = true;
        if (code === "run_active") run.busy = true;
        opts?.onRewindFailed?.(code === "rewind_conflict" || code === "rewind_unsupported");
        return;
      }
      if (items.length) setMessages((prev) => prev.map((m) => (m.id === userId ? { ...m, attachments: undefined } : m)));
      if (opts?.restoreText) returnToComposer(text, items);
      else restoreAttachments(items);
    };

    try {
      await pumpRun(run, (onEvent) => streamAskZeno(
        {
          domain: targetDomain,
          message: text,
          todo_id: targetTodoId,
          session_id: targetSid,
          ...(items.length ? { attachment_ids: items.map((a) => a.meta.id) } : {}),
          ...(rewind ? { rewind: { seq: rewind.seq, created_at: rewind.at } } : {}),
          ...prefBody,
        },
        onEvent,
        ctrl.signal,
      ), giveBack);

      if (run.detached) return "done";
      if (run.noActiveRun) {
        run.outcome = "done";
        patchAsst((cur) => finalizeTurn(cur, { status: "done" }, "complete"));
      } else if (!run.completed) {
        setSessionId(run.session);
        patchAsst((cur) => finalizeTurn(cur, { status: "error", errorText: cur.content ? askCtlText().streamCutPartial : askCtlText().streamEnded }, "interrupted"));
        giveBack();
        onToast(askCtlText().streamCut, { tone: "error" });
      }
    } catch (err) {
      if (run.detached) return "done";
      if (isAbort(err)) {
        run.outcome = "aborted";
        patchAsst(abortedTurn);
        // Stopped before the server answered: it knows whether the old messages are gone.
        if (rewind && !run.accepted) reloadAfterRunRef.current = true;
      } else {
        const errCode = (err as { data?: { code?: string } } | null)?.data?.code;
        const busy = errCode === "session_busy";
        if (busy) run.busy = true;
        const msg = busy ? askCtlText().sessionBusy : errMsg(err, askCtlText().askFailed);
        patchAsst((cur) => finalizeTurn(cur, { status: "error", errorText: msg, errorCode: errCode, busySessionId: busy ? targetSid : undefined }, "error"));
        giveBack(errCode);
        onToast(msg, { tone: "error" });
      }
    } finally {
      finishRun(run);
    }
    return run.outcome;
  }, [abortRef, activeDomain, activeRunRef, cancelledRunIdsRef, enginesRef, finishRun, isNewDraftRef, liveIdsRef, messagesRef, onToast, pendingCancelRef, pumpRun, reloadAfterRunRef, restoreAttachments, returnToComposer, runSessionRef, runSteersRef, sessionIdRef, sessionPrefRef, setIsNewDraft, setMessages, setSessionId, setStreaming, todoId]);
  const sendMessageRef = useRef(sendMessage);
  sendMessageRef.current = sendMessage;

  const steerMessage = useCallback(async (text: string) => {
    const run = runSteersRef.current;
    if (!run || run.finished || !abortRef.current) { void sendMessageRef.current(text, { restoreText: true }); return; }
    const targetSid = runSessionRef.current ?? sessionIdRef.current ?? MAIN_SESSION_ID;
    const steer: RunSteer = { key: `steer-${steerSeqRef.current++}`, text, state: "sending" };
    run.list.push(steer);
    setMessages((prev) => prev.map((m) => (m.id === run.asstId ? { ...m, steers: [...(m.steers ?? []), { key: steer.key, text, status: "pending" }] } : m)));
    let res: ChatSteerResult;
    try {
      res = await steerAskZeno(targetSid, text);
    } catch (err) {
      resolveSteer(run, steer, "queue", undefined, askCtlText().steerFailedQueued(errMsg(err, askCtlText().steerFailed)));
      return;
    }
    if (res.ok) {
      steer.id = res.steer_id;
      steer.state = "pending";
      const early = run.early.get(res.steer_id);
      if (early) resolveSteer(run, steer, early.status, early.at);
      else if (run.finished) resolveSteer(run, steer, "dropped");
      return;
    }
    const sendFresh = () => { steer.state = "settled"; patchSteer(run.asstId, steer.key, null); void sendMessageRef.current(text, { restoreText: true }); };
    if (res.code === "no_active_run") {
      if (run.finished) sendFresh(); else resolveSteer(run, steer, "queue");
      return;
    }
    if (res.code === "unsupported" && !run.finished) {
      if (replyNeedsOwner(run.asstId)) { resolveSteer(run, steer, "queue", undefined, askCtlText().steerNeedsOwner); return; }
      onToast(askCtlText().steerUnsupported, { tone: "warning" });
      sendFresh();
      return;
    }
    resolveSteer(run, steer, "queue", undefined, res.error || askCtlText().steerQueued);
  }, [abortRef, onToast, patchSteer, replyNeedsOwner, resolveSteer, runSessionRef, runSteersRef, sessionIdRef, setMessages]);

  /** A queued message the server put into the running reply. */
  const showQueuedSteer = useCallback((id: string, text: string) => {
    const run = runSteersRef.current;
    if (!run || run.finished) return;
    const steer: RunSteer = { key: `steer-${steerSeqRef.current++}`, id, text, state: "pending", fromQueue: true };
    run.list.push(steer);
    setMessages((prev) => prev.map((m) => (m.id === run.asstId ? { ...m, steers: [...(m.steers ?? []), { key: steer.key, text, status: "pending" }] } : m)));
    const early = run.early.get(id);
    if (early) resolveSteer(run, steer, early.status, early.at);
  }, [resolveSteer, runSteersRef, setMessages]);

  const attachActive = useCallback(async (active: ChatActiveRun) => {
    const session = active.session_id || MAIN_SESSION_ID;
    if (abortRef.current || !mountedRef.current || (sessionIdRef.current ?? MAIN_SESSION_ID) !== session) return;
    if (cancelledRunIdsRef.current.has(active.run_id)) return;
    const ctrl = new AbortController();
    abortRef.current = ctrl;
    runSessionRef.current = session;
    const seq = msgSeqRef.current++, at = active.started_at || new Date().toISOString(), asstId = `asst-${seq}`, userId = `user-${seq}`;
    setMessages((prev) => [
      ...prev.map((m) => (m.busySessionId ? { ...m, busySessionId: undefined } : m)),
      { id: userId, role: "user", content: active.user?.text ?? "", at, attachments: toAskAttachments(session, active.user?.attachments), status: "done", origin: active.origin, ...runUserPatch(active.user) },
      { id: asstId, role: "assistant", content: "", at, toolCalls: [], status: "running" },
    ]);
    setStreaming(true);
    const run = newRun(ctrl, asstId, userId, session, true);
    run.runId = active.run_id;
    activeRunRef.current = run;
    runSteersRef.current = run.steers;
    liveIdsRef.current.add(userId); liveIdsRef.current.add(asstId);
    const patchAsst = (fn: (cur: AskMessage) => AskMessage) => setMessages((prev) => prev.map((m) => (m.id === asstId ? fn(m) : m)));
    const dropBubbles = () => setMessages((prev) => prev.filter((m) => m.id !== userId && m.id !== asstId));
    void refreshQueue(session);
    try {
      await pumpRun(run, (onEvent) => attachAskZeno(session, 0, onEvent, ctrl.signal), () => {});
      if (run.detached) return;
      if (run.noActiveRun) dropBubbles();
      else if (!run.completed) patchAsst((cur) => finalizeTurn(cur, { status: "error", errorText: askCtlText().reattachLost }, "interrupted"));
    } catch (err) {
      if (run.detached) return;
      if (isAbort(err)) {
        run.outcome = "aborted";
        patchAsst(abortedTurn);
      } else if (isMissingRoute(err)) {
        activeSupportedRef.current = false;
        dropBubbles();
      } else {
        patchAsst((cur) => finalizeTurn(cur, { status: "error", errorText: errMsg(err, askCtlText().reattachFailed) }, "error"));
      }
    } finally {
      finishRun(run);
    }
  }, [abortRef, activeRunRef, activeSupportedRef, cancelledRunIdsRef, finishRun, liveIdsRef, mountedRef, pumpRun, refreshQueue, runSessionRef, runSteersRef, sessionIdRef, setMessages, setStreaming]);

  const checkActiveRun = useCallback(async (sid?: string) => {
    const targetSid = sid ?? sessionIdRef.current ?? MAIN_SESSION_ID;
    if (abortRef.current || checkingActiveRef.current === targetSid || !activeSupportedRef.current) return;
    checkingActiveRef.current = targetSid;
    try {
      const run = await getActiveRun(targetSid);
      if (run && !cancelledRunIdsRef.current.has(run.run_id) && !abortRef.current && mountedRef.current && (sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) {
        void attachActive(run);
      }
    } finally {
      if (checkingActiveRef.current === targetSid) checkingActiveRef.current = null;
    }
  }, [abortRef, activeSupportedRef, attachActive, cancelledRunIdsRef, getActiveRun, mountedRef, sessionIdRef]);

  return { sendMessage, sendMessageRef, steerMessage, showQueuedSteer, attachActive, checkActiveRun };
}
