import { useCallback, useRef, useState } from "react";
import {
  ApiError, enqueueChatMessage, fetchActiveChatRun, fetchChatQueue, isMissingRoute, moveChatQueueItem,
  removeChatQueueItem, resumeChatQueue, sendChatQueueItemNow, updateChatQueueItem,
} from "../../api";
import type { ChatActiveRun, ChatQueue, DomainScope } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import {
  MAIN_SESSION_ID, askCtlText, normalizeQueue, sleep,
  type AskMessage,
} from "./askModelHelpers";
import type { ReadyAttachment } from "./chatAttachments";

export function useAskQueue({
  sessionIdRef, activeDomain, todoId, mountedRef, abortRef, pendingCancelRef,
  messagesRef, checkActiveRef, attachActiveRef, refreshSessions, returnToComposer,
  onQueueShown, onToast,
}: {
  sessionIdRef: React.MutableRefObject<string | undefined>;
  activeDomain: DomainScope;
  todoId: string | undefined;
  mountedRef: React.MutableRefObject<boolean>;
  abortRef: React.MutableRefObject<AbortController | null>;
  pendingCancelRef: React.MutableRefObject<Promise<boolean> | null>;
  messagesRef: React.MutableRefObject<AskMessage[]>;
  checkActiveRef: React.MutableRefObject<(sid?: string) => Promise<void>>;
  attachActiveRef: React.MutableRefObject<(run: ChatActiveRun) => Promise<void>>;
  refreshSessions: () => Promise<unknown>;
  returnToComposer: (text: string, items: ReadyAttachment[]) => void;
  /** Ids of the queued messages, each time the queue was read. */
  onQueueShown: (ids: string[]) => void;
  onToast: ToastFn;
}) {
  const [queue, setQueueState] = useState<ChatQueue | null>(null);
  const [queueSupported, setQueueSupported] = useState(true);
  const [queueAction, setQueueAction] = useState<string | null>(null);

  const queueRef = useRef<ChatQueue | null>(null);
  const queueReqRef = useRef(0);
  const queueSupportedRef = useRef(true);
  const activeSupportedRef = useRef(true);
  const pollingRef = useRef(false);
  /** Session whose reply was stopped to send a queued message: the next run is that message. */
  const dispatchDueRef = useRef<string | null>(null);

  const clearQueueState = useCallback(() => {
    setQueueState(null);
    queueRef.current = null;
  }, []);

  const showQueue = useCallback((q: ChatQueue | null) => {
    queueRef.current = q;
    setQueueState(q);
    if (q) onQueueShown(q.items.map((x) => x.id));
  }, [onQueueShown]);
  const applyQueue = useCallback((next: ChatQueue | null) => {
    queueReqRef.current++;
    showQueue(normalizeQueue(next));
  }, [showQueue]);

  const markQueueUnsupported = useCallback(() => {
    queueSupportedRef.current = false;
    setQueueSupported(false);
    queueRef.current = null;
    setQueueState(null);
  }, []);

  const refreshQueue = useCallback(async (sid?: string): Promise<ChatQueue | null> => {
    if (!queueSupportedRef.current) return null;
    const targetSid = sid ?? sessionIdRef.current ?? MAIN_SESSION_ID;
    const req = ++queueReqRef.current;
    try {
      const { queue: q } = await fetchChatQueue(targetSid);
      const next = normalizeQueue(q);
      if (req === queueReqRef.current && (sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) showQueue(next);
      return next;
    } catch (err) {
      if (isMissingRoute(err)) markQueueUnsupported();
      return null;
    }
  }, [markQueueUnsupported, sessionIdRef, showQueue]);

  const getActiveRun = useCallback(async (sid?: string): Promise<ChatActiveRun | null> => {
    if (!activeSupportedRef.current) return null;
    const targetSid = sid ?? sessionIdRef.current ?? MAIN_SESSION_ID;
    try {
      const res = await fetchActiveChatRun(targetSid);
      return res.run && typeof res.run === "object" && res.run.run_id ? res.run : null;
    } catch (err) {
      if (isMissingRoute(err)) activeSupportedRef.current = false;
      return null;
    }
  }, [sessionIdRef]);

  const pollForDispatch = useCallback(async (targetSid: string) => {
    if (pollingRef.current || !activeSupportedRef.current) return;
    pollingRef.current = true;
    try {
      let emptySeen = 0;
      for (let i = 0; i < 10; i++) {
        await sleep(1000);
        if (!mountedRef.current || abortRef.current || (sessionIdRef.current ?? MAIN_SESSION_ID) !== targetSid) return;
        const run = await getActiveRun(targetSid);
        if (!mountedRef.current || abortRef.current || (sessionIdRef.current ?? MAIN_SESSION_ID) !== targetSid) return;
        if (run) { void attachActiveRef.current(run); return; }
        const q = await refreshQueue(targetSid);
        if (!q || q.paused) return;
        if (!q.items.length && ++emptySeen >= 2) return;
      }
    } finally {
      pollingRef.current = false;
    }
  }, [abortRef, attachActiveRef, getActiveRun, mountedRef, refreshQueue, sessionIdRef]);

  const afterRunEnded = useCallback(async (targetSid: string) => {
    if (messagesRef.current.some((m) => m.role === "assistant" && m.spawns?.length)) {
      void sleep(1500).then(() => {
        if (mountedRef.current && !pendingCancelRef.current && (sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) {
          void checkActiveRef.current(targetSid);
        }
      });
    }
    const due = dispatchDueRef.current === targetSid;
    dispatchDueRef.current = null;
    const q = await refreshQueue(targetSid);
    if (q && !q.paused && (q.items.length || due)) void pollForDispatch(targetSid);
  }, [checkActiveRef, messagesRef, mountedRef, pendingCancelRef, pollForDispatch, refreshQueue, sessionIdRef]);

  const queueMessage = useCallback(async (text: string, items: ReadyAttachment[]): Promise<boolean> => {
    const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
    const giveBack = () => returnToComposer(text, items);
    if (!queueSupportedRef.current) { onToast(askCtlText().queueUnsupported, { tone: "error" }); giveBack(); return false; }
    try {
      const { queue: q } = await enqueueChatMessage({
        session_id: targetSid, text, domain: activeDomain,
        ...(items.length ? { attachment_ids: items.map((a) => a.meta.id) } : {}), ...(todoId ? { todo_id: todoId } : {}),
      });
      if ((sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) applyQueue(q);
      void refreshSessions();
      return true;
    } catch (err) {
      if (isMissingRoute(err)) { markQueueUnsupported(); onToast(askCtlText().queueUnsupported, { tone: "error" }); }
      else onToast(errMsg(err, askCtlText().queueFailed), { tone: "error" });
      giveBack();
      return false;
    }
  }, [activeDomain, applyQueue, markQueueUnsupported, onToast, refreshSessions, returnToComposer, sessionIdRef, todoId]);

  /** One request about a queued message; its answer is the new queue. */
  const queueRequest = useCallback(async <R extends { queue: ChatQueue }>(id: string, request: (sid: string) => Promise<R>): Promise<R> => {
    const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
    setQueueAction(id);
    try {
      const res = await request(targetSid);
      if ((sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) applyQueue(res.queue);
      return res;
    } catch (err) {
      void refreshQueue(targetSid);
      throw err;
    } finally {
      setQueueAction((cur) => (cur === id ? null : cur));
    }
  }, [applyQueue, refreshQueue, sessionIdRef]);

  const removeQueued = useCallback(async (id: string) => {
    try {
      await queueRequest(id, (sid) => removeChatQueueItem(sid, id));
      void refreshSessions();
    } catch (err) {
      onToast(errMsg(err, askCtlText().deleteQueuedFailed), { tone: "error" });
    }
  }, [onToast, queueRequest, refreshSessions]);

  const moveQueued = useCallback(async (id: string, to: number) => {
    try {
      await queueRequest(id, (sid) => moveChatQueueItem(sid, id, to));
    } catch (err) {
      onToast(errMsg(err, askCtlText().moveQueuedFailed), { tone: "error" });
    }
  }, [onToast, queueRequest]);

  /** Answers the steer id when the message went into the running reply. */
  const sendQueuedNow = useCallback(async (id: string): Promise<string | undefined> => {
    try {
      const { mode, steer_id } = await queueRequest(id, (sid) => sendChatQueueItemNow(sid, id));
      const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
      if (mode === "steered") return steer_id;
      if (abortRef.current) dispatchDueRef.current = targetSid; else void pollForDispatch(targetSid);
      void refreshSessions();
    } catch (err) {
      onToast(errMsg(err, askCtlText().sendQueuedFailed), { tone: "error" });
    }
    return undefined;
  }, [abortRef, onToast, pollForDispatch, queueRequest, refreshSessions, sessionIdRef]);

  /** Changes a queued message in place; `gone`: it was sent meanwhile. */
  const saveQueued = useCallback(async (id: string, text: string, items: ReadyAttachment[]): Promise<"saved" | "gone" | "failed"> => {
    try {
      await queueRequest(id, (sid) => updateChatQueueItem({ session_id: sid, id, text, attachment_ids: items.map((a) => a.meta.id) }));
      return "saved";
    } catch (err) {
      if (err instanceof ApiError && err.code === "not_found") return "gone";
      onToast(errMsg(err, askCtlText().saveQueuedFailed), { tone: "error" });
      return "failed";
    }
  }, [onToast, queueRequest]);

  const resumeQueue = useCallback(async () => {
    const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
    setQueueAction("resume");
    try {
      const { queue: q } = await resumeChatQueue(targetSid);
      if ((sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) applyQueue(q);
      void pollForDispatch(targetSid);
      void refreshSessions();
    } catch (err) {
      onToast(errMsg(err, askCtlText().resumeFailed), { tone: "error" });
      void refreshQueue(targetSid);
    } finally {
      setQueueAction((cur) => (cur === "resume" ? null : cur));
    }
  }, [applyQueue, onToast, pollForDispatch, refreshQueue, refreshSessions, sessionIdRef]);

  return {
    queue, queueSupported, queueAction, activeSupportedRef,
    clearQueueState, refreshQueue, getActiveRun, afterRunEnded,
    queueMessage, removeQueued, moveQueued, sendQueuedNow, saveQueued, resumeQueue,
  };
}
