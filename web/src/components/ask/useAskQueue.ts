import { useCallback, useRef, useState } from "react";
import {
  enqueueChatMessage, fetchActiveChatRun, fetchChatQueue, isMissingRoute,
  removeChatQueueItem, resumeChatQueue,
} from "../../api";
import type { ChatActiveRun, ChatQueue, DomainScope } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import {
  MAIN_SESSION_ID, askCtlText, normalizeQueue, queuedToComposer, sleep,
  type AskMessage,
} from "./askModelHelpers";
import type { ReadyAttachment } from "./chatAttachments";

export function useAskQueue({
  sessionIdRef, activeDomain, todoId, mountedRef, abortRef, pendingCancelRef,
  messagesRef, checkActiveRef, attachActiveRef, refreshSessions, returnToComposer,
  nextAttachmentKey, onToast,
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
  nextAttachmentKey: () => string;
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

  const clearQueueState = useCallback(() => {
    setQueueState(null);
    queueRef.current = null;
  }, []);

  const applyQueue = useCallback((next: ChatQueue | null) => {
    queueReqRef.current++;
    const q = normalizeQueue(next);
    queueRef.current = q;
    setQueueState(q);
  }, []);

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
      if (req === queueReqRef.current && (sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) {
        queueRef.current = next;
        setQueueState(next);
      }
      return next;
    } catch (err) {
      if (isMissingRoute(err)) markQueueUnsupported();
      return null;
    }
  }, [markQueueUnsupported, sessionIdRef]);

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
    const q = await refreshQueue(targetSid);
    if (q && q.items.length && !q.paused) void pollForDispatch(targetSid);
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

  const removeQueued = useCallback(async (id: string, edit = false) => {
    const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
    const item = queueRef.current?.items.find((x) => x.id === id);
    if (!item) return;
    setQueueAction(id);
    try {
      const { queue: q } = await removeChatQueueItem(targetSid, id);
      if ((sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) {
        applyQueue(q);
        if (edit) returnToComposer(item.text, (item.attachments ?? []).map((a) => queuedToComposer(targetSid, a, nextAttachmentKey())));
      }
      void refreshSessions();
    } catch (err) {
      onToast(errMsg(err, edit ? askCtlText().editQueuedFailed : askCtlText().deleteQueuedFailed), { tone: "error" });
      void refreshQueue(targetSid);
    } finally {
      setQueueAction((cur) => (cur === id ? null : cur));
    }
  }, [applyQueue, nextAttachmentKey, onToast, refreshQueue, refreshSessions, returnToComposer, sessionIdRef]);

  const editQueued = useCallback((id: string) => removeQueued(id, true), [removeQueued]);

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
    queueMessage, removeQueued, editQueued, resumeQueue,
  };
}
