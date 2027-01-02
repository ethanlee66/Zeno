import { useCallback, useEffect, useMemo, useRef, useState, type SetStateAction } from "react";
import {
  cancelAskZeno, decideChatPermission, deleteChatSession, fetchChatEngines,
  fetchChatSession, fetchChatSessions, fetchMainChatHistory, fetchMainChatSession, handoffChatToSession,
  pinChatSession, renameChatSession, updateChatPermissionMode,
} from "../../api";
import { brainConfigChanged } from "../../configBus";
import { tr } from "../../i18n";
import type {
  ChatActiveRun, ChatEnginePref, ChatEngines, ChatPermissionDecision,
  ChatPermissionMode, ChatSession, ChatSessionSummary, DomainScope, Draft,
} from "../../types";
import { errMsg } from "../../utils/common";
import { subscribeRunnerModelsInvalidated } from "../RunnerModelPicker";
import {
  MAIN_SESSION_ID, SESSION_IDLE_POLL_MS, SESSION_POLL_MS,
  askCtlText, generateSessionId, historyToMessages, isThreadMessage, mergeReloaded,
  normalizeChatPermissionMode, prependHistory, recordsToMessages,
  replaceMessageItem, sessionLabel,
  type AskMessage, type AskPermission, type AskSteer, type AskZenoTarget,
  type RunState, type RunSteers, type SendOptions, type SendOutcome,
  type UseAskZenoOptions,
} from "./askModelHelpers";
import {
  NEW_DRAFT_KEY, isNewer, markSeen, markUnseen, pruneDraftTexts, pruneSeen, readDraftTexts, readSeen, writeDraftText, writeSeen,
} from "./askLocalState";
import { isReadyAttachment, joinDraftText, type ReadyAttachment } from "./chatAttachments";
import { migrateModelStorage, resolveEnginePref } from "./enginePref";
import { useAskAttachments } from "./useAskAttachments";
import { useAskEdit, type AskEdit } from "./useAskEdit";
import { useAskQueue } from "./useAskQueue";
import { useAskStreamRunner } from "./useAskStreamRunner";
import { useChildTopics } from "./useChildTopics";

export {
  MAIN_SESSION_ID,
  type AskMessage, type AskPermission, type AskSteer, type AskZenoTarget,
  type SendOptions, type SendOutcome, type UseAskZenoOptions,
};

migrateModelStorage();

/** Unsent composer content; only the text outlives the page. `sid`: the new topic its attachments were uploaded to. */
interface ComposerDraft { text: string; attachments: ReadyAttachment[]; sid?: string; edit?: AskEdit; }

export function useAskZeno({ onToast }: UseAskZenoOptions) {
  const [sessions, setSessions] = useState<ChatSessionSummary[]>([]);
  const [unreadIds, setUnreadIds] = useState<Set<string>>(() => new Set());
  const [isNewDraft, setIsNewDraft] = useState(false);
  const [sessionDomain, setSessionDomain] = useState<DomainScope>("all");
  const [todoId, setTodoId] = useState<string | undefined>();
  const [todoTitle, setTodoTitle] = useState<string | undefined>();
  const [todoDomain, setTodoDomain] = useState<DomainScope | undefined>();
  const [sessionId, setSessionId] = useState<string | undefined>();
  const [messages, setMessages] = useState<AskMessage[]>([]);
  const [archivedCount, setArchivedCount] = useState(0);
  // Next page of the main chat's archive: undefined = none loaded yet, null = nothing older.
  const [historyCursor, setHistoryCursor] = useState<string | null | undefined>(undefined);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [input, setInputState] = useState(() => readDraftTexts()[MAIN_SESSION_ID] ?? "");
  const [streaming, setStreaming] = useState(false);
  const [engines, setEngines] = useState<ChatEngines | null>(null);
  // This session's own engine choice as stored or picked: null = follow the default, undefined = session not loaded yet.
  const [sessionPref, setSessionPrefState] = useState<ChatEnginePref | null | undefined>(undefined);
  const [savingPermissionMode, setSavingPermissionMode] = useState(false);

  const savingPermissionRef = useRef(false);
  const sessionsRef = useRef(sessions);
  sessionsRef.current = sessions;
  const inputRef = useRef(input);
  inputRef.current = input;
  const draftsRef = useRef<Map<string, ComposerDraft> | null>(null);
  draftsRef.current ??= new Map(Object.entries(readDraftTexts()).map(([id, text]) => [id, { text, attachments: [] }]));
  const newDraftSidRef = useRef<string | undefined>(undefined);
  const editRef = useRef<AskEdit | undefined>(undefined);
  const cancelledRunIdsRef = useRef(new Set<string>());
  const lastFocusCheckRef = useRef(0);
  const liveIdsRef = useRef(new Set<string>());
  const reloadAfterRunRef = useRef(false);
  const sessionIdRef = useRef<string | undefined>(sessionId);
  sessionIdRef.current = sessionId;
  const isNewDraftRef = useRef(isNewDraft);
  isNewDraftRef.current = isNewDraft;
  const sessionDomainRef = useRef<DomainScope>(sessionDomain);
  sessionDomainRef.current = sessionDomain;
  const mountedRef = useRef(true);
  const enginesRef = useRef<ChatEngines | null>(null);
  const sessionPrefRef = useRef<ChatEnginePref | null | undefined>(undefined);
  const prefPickedRef = useRef(false);
  const selectReqRef = useRef(0);
  const activeRunRef = useRef<RunState | null>(null);
  const abortRef = useRef<AbortController | null>(null);
  const runSessionRef = useRef<string | undefined>(undefined);
  const pendingCancelRef = useRef<Promise<boolean> | null>(null);
  const lastLaunchKeyRef = useRef("");
  const runSteersRef = useRef<RunSteers | null>(null);
  const messagesRef = useRef<AskMessage[]>(messages);
  messagesRef.current = messages;
  const blankStateRef = useRef(true);
  blankStateRef.current = !sessionId && messages.length === 0 && !todoId && !streaming;
  const prevRunsRef = useRef(new Map<string, { running: boolean; pendingPermission: boolean; title: string }>());
  const sessionsReqRef = useRef(0);
  const viewersRef = useRef(0);
  /** A child topic covers the chat, which then does not count as being looked at. */
  const topicOpenRef = useRef(false);
  /** The session whose stored messages are shown, and its `updated_at` when they were read. */
  const loadedRef = useRef<{ id: string; updatedAt: string } | null>(null);
  const syncingRef = useRef(false);
  const mainNewsRef = useRef<{ updatedAt: string; shownAt?: string } | null>(null);
  const olderReqRef = useRef(0);

  const attachActiveRef = useRef<(run: ChatActiveRun) => Promise<void>>(async () => {});
  const loadSessionRef = useRef<(id: string, opts?: { attach?: boolean }) => Promise<void>>(async () => {});
  const checkActiveRef = useRef<(sid?: string) => Promise<void>>(async () => {});
  const syncSessionRef = useRef<(id: string) => Promise<void>>(async () => {});

  const currentSessionId = sessionId ?? MAIN_SESSION_ID;
  const activeDomain: DomainScope = todoId && todoDomain ? todoDomain : sessionDomain;
  const canUnbindTodo = Boolean(todoId && (currentSessionId === MAIN_SESSION_ID || isNewDraft || sessionDomain === "all" || messages.length === 0));

  const dropDraft = useCallback((key: string) => { draftsRef.current?.delete(key); writeDraftText(key, ""); }, []);
  /** Draft slot of the composer in session `sid`; a new topic whose first message went out frees the shared slot. */
  const draftKey = useCallback((sid: string): string => {
    if (sid !== newDraftSidRef.current) return sid;
    if (isNewDraftRef.current) return NEW_DRAFT_KEY;
    newDraftSidRef.current = undefined;
    dropDraft(NEW_DRAFT_KEY);
    return sid;
  }, [dropDraft]);
  const showInput = useCallback((text: string) => { inputRef.current = text; setInputState(text); }, []);
  const setInput = useCallback((next: SetStateAction<string>) => {
    const text = typeof next === "function" ? next(inputRef.current) : next;
    showInput(text);
    // The stored draft stays the one that was put aside.
    if (editRef.current) return;
    const key = draftKey(sessionIdRef.current ?? MAIN_SESSION_ID);
    if (text.trim()) writeDraftText(key, text); else dropDraft(key);
  }, [draftKey, dropDraft, showInput]);

  const {
    attachments, attachmentsRef, updateAttachments, abortAllUploads,
    addFiles, removeAttachment, restoreAttachments, takeAttachments, returnToComposer: returnToInput,
    nextAttachmentKey,
  } = useAskAttachments({ sessionIdRef, setInput, onToast });
  const { edit, setEdit, cancelEdit, onQueueShown, editQueued, editSent, submitEdit } = useAskEdit({
    inputRef, attachmentsRef, setInput, updateAttachments, abortAllUploads, onToast,
  }, editRef);
  /** A message that did not go out: back in the message box, or behind the message that is being changed there. */
  const returnToComposer = useCallback((text: string, items: ReadyAttachment[]) => {
    const cur = editRef.current;
    if (!cur) { returnToInput(text, items); return; }
    const aside = { text: joinDraftText(text, cur.aside.text), attachments: [...items, ...cur.aside.attachments] };
    setEdit({ ...cur, aside });
    writeDraftText(draftKey(sessionIdRef.current ?? MAIN_SESSION_ID), aside.text);
  }, [draftKey, returnToInput, setEdit]);

  const setSessionPref = useCallback((pref: ChatEnginePref | null | undefined, picked = false) => {
    sessionPrefRef.current = pref; prefPickedRef.current = picked;
    setSessionPrefState(pref);
  }, []);
  // Judged against the catalog on every render, so a pref survives engines that load after the session.
  const enginePref = useMemo(() => resolveEnginePref(sessionPref, engines) ?? null, [sessionPref, engines]);

  const refreshEngines = useCallback(async () => {
    try {
      const res = await fetchChatEngines();
      const next: ChatEngines = {
        default: res.default ?? null,
        catalog: res.catalog ?? null,
        chat_permission_mode: normalizeChatPermissionMode(res.chat_permission_mode),
      };
      enginesRef.current = next;
      setEngines(next);
    } catch { /* non-fatal */ }
  }, []);

  const updateUnread = useCallback((list: ChatSessionSummary[]) => {
    const seen = readSeen() ?? {};
    const ids = list.filter((s) => {
      if (!isNewer(s.updated_at, seen[s.id])) return false;
      if (s.id !== MAIN_SESSION_ID) return true;
      const news = mainNewsRef.current;
      return news?.updatedAt === s.updated_at && isNewer(news.shownAt, seen[s.id]);
    }).map((s) => s.id);
    setUnreadIds((cur) => (cur.size === ids.length && ids.every((id) => cur.has(id)) ? cur : new Set(ids)));
  }, []);

  // Reminders and triage notes also move the main chat's `updated_at`, but the thread hides them: look once per change
  // for a message the owner would actually see before calling it unread.
  const checkMainNews = useCallback(async (list: ChatSessionSummary[]) => {
    const main = list.find((s) => s.id === MAIN_SESSION_ID);
    if (!main || main.running || mainNewsRef.current?.updatedAt === main.updated_at || !isNewer(main.updated_at, readSeen()?.[main.id])) return;
    try {
      const { session } = await fetchMainChatSession();
      mainNewsRef.current = { updatedAt: main.updated_at, shownAt: recordsToMessages(session).filter(isThreadMessage).at(-1)?.at };
      if (mountedRef.current) updateUnread(list);
    } catch { /* the next poll tries again */ }
  }, [updateUnread]);

  const refreshSessions = useCallback(async (): Promise<ChatSessionSummary[] | null> => {
    const req = ++sessionsReqRef.current;
    try {
      const res = await fetchChatSessions();
      if (req !== sessionsReqRef.current || !mountedRef.current) return null;
      const list = Array.isArray(res.sessions) ? res.sessions : [];
      const curSid = sessionIdRef.current ?? MAIN_SESSION_ID;
      const prev = prevRunsRef.current;
      const cur = list.find((s) => s.id === curSid);
      const viewing = viewersRef.current > 0 && document.visibilityState === "visible" && !isNewDraftRef.current && !topicOpenRef.current;
      if (sessionIdRef.current && cur?.running && !prev.get(curSid)?.running && !abortRef.current && !isNewDraftRef.current && !pendingCancelRef.current) {
        void checkActiveRef.current(curSid);
      } else if (cur && !cur.running && viewing && (loadedRef.current
        ? loadedRef.current.id === curSid && isNewer(cur.updated_at, loadedRef.current.updatedAt)
        // A new topic after its first reply: nothing stored was read yet.
        : messagesRef.current.length > 0)) {
        void syncSessionRef.current(curSid);
      }
      for (const s of list) {
        const before = prev.get(s.id);
        const label = sessionLabel(s);
        if (before?.running && !s.running && s.id !== curSid) {
          onToast(askCtlText().bgSessionDone(label));
        } else if (!before?.pendingPermission && s.pending_permission && s.id !== curSid) {
          onToast(askCtlText().bgSessionPermission(label));
        }
      }
      if (list.length) {
        const known = new Set([MAIN_SESSION_ID, NEW_DRAFT_KEY, curSid, ...list.map((s) => s.id)]);
        pruneDraftTexts((id) => known.has(id));
        pruneSeen((id) => known.has(id));
        // Nothing recorded in this browser yet: start with everything seen.
        if (!readSeen()) writeSeen(Object.fromEntries(list.map((s) => [s.id, s.updated_at])));
        if (viewing) markSeen(curSid, cur?.updated_at);
        updateUnread(list);
        void checkMainNews(list);
      }
      const nextMap = new Map<string, { running: boolean; pendingPermission: boolean; title: string }>();
      for (const s of list) nextMap.set(s.id, { running: Boolean(s.running), pendingPermission: Boolean(s.pending_permission), title: sessionLabel(s) });
      prevRunsRef.current = nextMap;
      setSessions((shown) => (JSON.stringify(shown) === JSON.stringify(list) ? shown : list));
      return list;
    } catch {
      return null;
    }
  }, [checkMainNews, onToast, updateUnread]);

  const topics = useChildTopics({ sessions, refreshSessions, onToast });
  topicOpenRef.current = topics.open !== null;
  const closeTopic = topics.close;

  const {
    queue, queueSupported, queueAction, activeSupportedRef,
    clearQueueState, refreshQueue, getActiveRun, afterRunEnded,
    queueMessage, removeQueued, moveQueued, sendQueuedNow: sendNow, saveQueued, resumeQueue,
  } = useAskQueue({
    sessionIdRef, activeDomain, todoId, mountedRef, abortRef, pendingCancelRef,
    messagesRef, checkActiveRef, attachActiveRef, refreshSessions, returnToComposer,
    onQueueShown, onToast,
  });

  const { sendMessage, sendMessageRef, steerMessage, showQueuedSteer, attachActive, checkActiveRun } = useAskStreamRunner({
    sessionIdRef, activeDomain, todoId, sessionPrefRef, enginesRef, setEngines, setSessionId,
    setIsNewDraft, isNewDraftRef, setSessionDomain, setMessages, messagesRef, setStreaming,
    mountedRef, abortRef, activeRunRef, runSessionRef, runSteersRef, liveIdsRef,
    reloadAfterRunRef, pendingCancelRef, cancelledRunIdsRef, activeSupportedRef,
    loadSessionRef, checkActiveRef, refreshSessions, refreshQueue, getActiveRun,
    afterRunEnded, queueMessage, restoreAttachments, returnToComposer, onToast,
  });
  attachActiveRef.current = attachActive;
  checkActiveRef.current = checkActiveRun;

  const sendQueuedNow = async (id: string) => {
    const text = queue?.items.find((x) => x.id === id)?.text ?? "";
    const steerId = await sendNow(id);
    if (steerId) showQueuedSteer(steerId, text);
  };

  useEffect(() => { void refreshEngines(); void refreshSessions(); }, [refreshEngines, refreshSessions]);
  useEffect(() => {
    const offs = [brainConfigChanged.on(() => { void refreshEngines(); }), subscribeRunnerModelsInvalidated(() => { void refreshEngines(); })];
    return () => offs.forEach((off) => off());
  }, [refreshEngines]);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (activeRunRef.current) activeRunRef.current.detached = true;
      abortRef.current?.abort();
    };
  }, []);

  const currentPollId = sessionId ?? MAIN_SESSION_ID;
  const anyBgSessionRunning = topics.working || sessions.some((s) => s.running && !(streaming && s.id === currentPollId));
  useEffect(() => {
    const id = window.setInterval(() => {
      if (document.visibilityState === "visible" && mountedRef.current) void refreshSessions();
    }, anyBgSessionRunning ? SESSION_POLL_MS : SESSION_IDLE_POLL_MS);
    return () => window.clearInterval(id);
  }, [anyBgSessionRunning, refreshSessions]);

  const setChatPermissionMode = useCallback(async (nextMode: ChatPermissionMode): Promise<boolean> => {
    if (savingPermissionRef.current) return false;
    savingPermissionRef.current = true; setSavingPermissionMode(true);
    try {
      const res = await updateChatPermissionMode(nextMode);
      if (res.ok && res.mode) {
        const mode = normalizeChatPermissionMode(res.mode);
        setEngines((prev) => {
          const next: ChatEngines = prev ? { ...prev, chat_permission_mode: mode } : { default: null, catalog: null, chat_permission_mode: mode };
          enginesRef.current = next;
          return next;
        });
        brainConfigChanged.emit("ask");
        onToast(askCtlText().permSwitchedMode(mode));
        return true;
      }
      onToast(res.error || askCtlText().permSwitchFailed, { tone: "error" });
      return false;
    } catch (err) {
      onToast(errMsg(err, askCtlText().permSwitchFailed), { tone: "error" });
      return false;
    } finally {
      savingPermissionRef.current = false; setSavingPermissionMode(false);
    }
  }, [onToast]);


  const chooseEnginePref = useCallback((pref: ChatEnginePref | null) => setSessionPref(pref, true), [setSessionPref]);

  const detachCurrentStream = useCallback(() => {
    const run = activeRunRef.current;
    if (run) {
      run.detached = true;
      if (!run.completed) {
        const sid = run.session;
        const existing = prevRunsRef.current.get(sid);
        prevRunsRef.current.set(sid, { running: true, pendingPermission: existing?.pendingPermission ?? false, title: existing?.title ?? (sid === MAIN_SESSION_ID ? tr().ask.sessions.main : tr().ask.sessions.untitled) });
        setSessions((prev) => {
          if (prev.some((s) => s.id === sid)) return prev.map((s) => (s.id === sid ? { ...s, running: true } : s));
          const now = new Date().toISOString();
          const row: ChatSessionSummary = {
            id: sid, domain: sessionDomainRef.current, title: existing?.title ?? "", created_at: now, updated_at: now,
            message_count: 0, is_main: sid === MAIN_SESSION_ID, running: true, pending_permission: false, queue_count: 0,
          };
          const main = prev.find((s) => s.is_main);
          const rest = prev.filter((s) => !s.is_main);
          return main ? [main, row, ...rest] : [row, ...rest];
        });
      }
      run.ctrl.abort();
    }
    activeRunRef.current = null;
    abortRef.current = null;
    runSessionRef.current = undefined;
    runSteersRef.current = null;
    liveIdsRef.current.clear();
    reloadAfterRunRef.current = false;
    setStreaming(false);
    abortAllUploads();
  }, [abortAllUploads]);

  const stopStreaming = useCallback(() => {
    if (abortRef.current && runSessionRef.current) {
      const runId = activeRunRef.current?.runId;
      if (runId) cancelledRunIdsRef.current.add(runId);
      const pending = cancelAskZeno(runSessionRef.current);
      pendingCancelRef.current = pending;
      void pending.finally(() => { if (pendingCancelRef.current === pending) pendingCancelRef.current = null; });
    }
    abortRef.current?.abort();
  }, []);

  const syncSubagents = useCallback((sid: string, followupStarted: boolean) => {
    if (!mountedRef.current || abortRef.current || pendingCancelRef.current || isNewDraftRef.current || (sessionIdRef.current ?? MAIN_SESSION_ID) !== sid) return;
    if (followupStarted) void loadSessionRef.current(sid); else void checkActiveRef.current(sid);
  }, []);

  const stopBackgroundRun = useCallback(async (messageId: string, runSessionId: string) => {
    const note = (await cancelAskZeno(runSessionId)) ? askCtlText().stoppedPrev : askCtlText().prevEnded;
    setMessages((prev) => prev.map((m) => (m.id === messageId ? { ...m, busySessionId: undefined, errorText: note } : m)));
    void refreshSessions();
  }, [refreshSessions]);

  /** Shows a stored session: shared by an explicit load and a background sync. */
  const applySession = useCallback((s: ChatSession) => {
    loadedRef.current = { id: s.id, updatedAt: s.updated_at };
    setArchivedCount(s.archived_count ?? 0);
    // A reload keeps a pick the owner hasn't sent yet.
    if (!prefPickedRef.current) setSessionPref(s.engine_pref ?? null);
    setMessages((prev) => mergeReloaded(prev, s, liveIdsRef.current));
  }, [setSessionPref]);

  const fetchSession = (id: string) => (id === MAIN_SESSION_ID ? fetchMainChatSession() : fetchChatSession(id));

  // The open, idle chat changed on the server (an event, another window, the bot). Dropped when a send, a run or a
  // switch happens meanwhile: the session list notices the difference again afterwards.
  const syncSession = useCallback(async (id: string) => {
    if (syncingRef.current) return;
    syncingRef.current = true;
    const req = selectReqRef.current, lastId = messagesRef.current.at(-1)?.id;
    try {
      const { session: s } = await fetchSession(id);
      if (req !== selectReqRef.current || !mountedRef.current || abortRef.current || messagesRef.current.at(-1)?.id !== lastId) return;
      applySession(s);
    } catch { /* the next poll tries again */ } finally {
      syncingRef.current = false;
    }
  }, [applySession]);
  syncSessionRef.current = syncSession;

  const loadSession = useCallback(async (id: string, opts?: { attach?: boolean }): Promise<void> => {
    const reqId = ++selectReqRef.current;
    if (id !== (sessionIdRef.current ?? MAIN_SESSION_ID)) setSessionPref(undefined);
    setSessionId(id); sessionIdRef.current = id;
    setIsNewDraft(false); isNewDraftRef.current = false;
    try {
      const { session: s } = await fetchSession(id);
      if (reqId !== selectReqRef.current || !mountedRef.current) return;
      setSessionId(s.id); sessionIdRef.current = s.id;
      setSessionDomain(s.domain || "all"); sessionDomainRef.current = s.domain || "all";
      if (s.todo_id) {
        setTodoId(s.todo_id);
        setTodoDomain(s.domain !== "all" ? s.domain : undefined);
      } else if (id !== MAIN_SESSION_ID) {
        setTodoId(undefined); setTodoTitle(undefined); setTodoDomain(undefined);
      }
      applySession(s);
      void refreshQueue(s.id);
      void refreshSessions();
      if (opts?.attach !== false) void checkActiveRun(s.id);
    } catch (err) {
      if (reqId === selectReqRef.current) onToast(errMsg(err, askCtlText().loadSessionFailed), { tone: "error" });
    }
  }, [applySession, checkActiveRun, onToast, refreshQueue, refreshSessions, setSessionPref]);
  loadSessionRef.current = loadSession;

  /** Prepends an older page of the main chat; `beforeInsert` runs right before the rows are added. */
  const loadOlder = useCallback(async (beforeInsert: () => void) => {
    const req = ++olderReqRef.current;
    let cursor = historyCursor;
    setLoadingOlder(true);
    try {
      // A page can hold nothing to show (hidden notes, rows already on screen): go on to the next one.
      for (let i = 0; i < 5 && cursor !== null; i++) {
        const res = await fetchMainChatHistory(cursor);
        if (req !== olderReqRef.current || !mountedRef.current) return;
        cursor = res.next_before ?? null;
        const page = historyToMessages(res.messages ?? []);
        const known = messagesRef.current;
        const merged = prependHistory(known, page);
        const added = merged.slice(0, merged.length - known.length);
        setHistoryCursor(cursor);
        if (added.length) {
          beforeInsert();
          setMessages((prev) => prependHistory(prev, page));
        }
        if (added.some(isThreadMessage)) break;
      }
    } catch (err) {
      if (req === olderReqRef.current) onToast(errMsg(err, askCtlText().loadSessionFailed), { tone: "error" });
    } finally {
      if (req === olderReqRef.current) setLoadingOlder(false);
    }
  }, [historyCursor, onToast]);

  const clearThread = useCallback(() => {
    setMessages([]);
    clearQueueState();
    setArchivedCount(0);
    loadedRef.current = null;
    olderReqRef.current++;
    setHistoryCursor(undefined); setLoadingOlder(false);
  }, [clearQueueState]);

  const saveDraftFor = useCallback((sid: string = MAIN_SESSION_ID) => {
    let key = draftKey(sid);
    let text = inputRef.current;
    const drafts = draftsRef.current!, ready = attachmentsRef.current.filter(isReadyAttachment);
    const open = editRef.current;
    if (!text.trim() && !ready.length && !open) { dropDraft(key); return; }
    if (key !== NEW_DRAFT_KEY && key !== MAIN_SESSION_ID && !abortRef.current && !prevRunsRef.current.has(key)) {
      // The first send of a new topic failed, so no list row leads back here: keep the text as the new-topic draft.
      dropDraft(key);
      text = joinDraftText(text, drafts.get(NEW_DRAFT_KEY)?.text ?? "");
      key = NEW_DRAFT_KEY;
    }
    drafts.set(key, { text, attachments: ready, sid, edit: open });
    writeDraftText(key, open ? open.aside.text : text);
  }, [attachmentsRef, draftKey, dropDraft]);

  const restoreDraftFor = useCallback((sid: string) => {
    const saved = draftsRef.current!.get(sid);
    setEdit(saved?.edit);
    showInput(saved?.text ?? "");
    updateAttachments(() => saved?.attachments ?? []);
  }, [setEdit, showInput, updateAttachments]);

  const markSessionSeen = useCallback((id: string) => {
    markSeen(id, sessionsRef.current.find((s) => s.id === id)?.updated_at);
    updateUnread(sessionsRef.current);
  }, [updateUnread]);

  const selectSession = useCallback((id: string) => {
    closeTopic();
    markSessionSeen(id);
    if (id === sessionIdRef.current && !isNewDraftRef.current) return;
    saveDraftFor(sessionIdRef.current);
    detachCurrentStream();
    clearThread();
    setTodoId(undefined); setTodoTitle(undefined); setTodoDomain(undefined);
    setSessionDomain("all"); sessionDomainRef.current = "all";
    restoreDraftFor(id);
    void loadSession(id);
  }, [clearThread, closeTopic, detachCurrentStream, loadSession, markSessionSeen, restoreDraftFor, saveDraftFor]);

  /** Opens a new topic with the one unsent new-topic draft; `blank` (a message is about to be sent) leaves that draft alone. */
  const createNewSession = useCallback((opts?: { domain?: DomainScope; todoId?: string; todoTitle?: string; blank?: boolean }): string => {
    closeTopic();
    saveDraftFor(sessionIdRef.current);
    detachCurrentStream();
    selectReqRef.current++;
    const draft = opts?.blank ? undefined : draftsRef.current!.get(NEW_DRAFT_KEY);
    const nextId = draft?.sid ?? generateSessionId();
    if (!opts?.blank) newDraftSidRef.current = nextId;
    const dom = opts?.domain ?? "all";
    setSessionId(nextId); sessionIdRef.current = nextId;
    setIsNewDraft(true); isNewDraftRef.current = true;
    setSessionPref(null);
    setSessionDomain(dom); sessionDomainRef.current = dom;
    setTodoId(opts?.todoId); setTodoTitle(opts?.todoId ? opts.todoTitle : undefined); setTodoDomain(opts?.todoId ? dom : undefined);
    clearThread();
    setEdit(undefined);
    showInput(draft?.text ?? "");
    updateAttachments(() => draft?.attachments ?? []);
    return nextId;
  }, [clearThread, closeTopic, detachCurrentStream, saveDraftFor, setEdit, setSessionPref, showInput, updateAttachments]);

  const deleteSession = useCallback(async (id: string): Promise<boolean> => {
    if (id === MAIN_SESSION_ID) return false;
    if (isNewDraftRef.current && sessionIdRef.current === id) {
      setInput(""); updateAttachments(() => []);
      selectSession(MAIN_SESSION_ID);
      return true;
    }
    try {
      await deleteChatSession(id);
      dropDraft(id);
      prevRunsRef.current.delete(id);
      setSessions((prev) => prev.filter((s) => s.id !== id));
      if (sessionIdRef.current === id) {
        detachCurrentStream();
        clearThread();
        setTodoId(undefined); setTodoTitle(undefined); setTodoDomain(undefined);
        setSessionDomain("all"); sessionDomainRef.current = "all";
        restoreDraftFor(MAIN_SESSION_ID);
        void loadSession(MAIN_SESSION_ID);
      } else {
        void refreshSessions();
      }
      return true;
    } catch (err) {
      onToast(errMsg(err, askCtlText().deleteSessionFailed), { tone: "error" });
      return false;
    }
  }, [clearThread, detachCurrentStream, dropDraft, loadSession, onToast, refreshSessions, restoreDraftFor, selectSession, setInput, updateAttachments]);

  const renameSession = useCallback(async (id: string, title: string): Promise<boolean> => {
    try {
      const res = await renameChatSession(id, title);
      setSessions((prev) => prev.map((s) => (s.id === id ? { ...s, title: res.title } : s)));
      void refreshSessions();
      return true;
    } catch (err) {
      onToast(errMsg(err, askCtlText().renameFailed), { tone: "error" });
      return false;
    }
  }, [onToast, refreshSessions]);

  const pinSession = useCallback(async (id: string, pinned: boolean) => {
    const show = (next: boolean) => setSessions((prev) => prev.map((s) => (s.id === id ? { ...s, pinned: next } : s)));
    // A list asked for before the click must not undo it on the screen.
    sessionsReqRef.current++;
    show(pinned);
    try {
      await pinChatSession(id, pinned);
      void refreshSessions();
    } catch (err) {
      show(!pinned);
      onToast(errMsg(err, askCtlText().pinFailed), { tone: "error" });
    }
  }, [onToast, refreshSessions]);

  const setSessionUnread = useCallback((s: ChatSessionSummary, unread: boolean) => {
    if (unread) markUnseen(s.id); else markSeen(s.id, s.updated_at);
    updateUnread(sessions);
  }, [sessions, updateUnread]);

  /** Called by every mounted Ask Zeno view (page or open drawer); returns the leave function. */
  const enterView = useCallback(() => {
    viewersRef.current++;
    return () => { viewersRef.current--; };
  }, []);

  useEffect(() => {
    const onVisible = () => {
      if (document.visibilityState !== "visible" || !mountedRef.current) return;
      const now = Date.now();
      if (now - lastFocusCheckRef.current < 1500) return;
      lastFocusCheckRef.current = now;
      void refreshSessions();
      const curSid = sessionIdRef.current;
      if (!curSid || isNewDraftRef.current) return;
      void refreshQueue(curSid);
      if (abortRef.current || !activeSupportedRef.current) return;
      void (async () => {
        const run = await getActiveRun(curSid);
        if (run && !abortRef.current && mountedRef.current && sessionIdRef.current === curSid) void loadSessionRef.current(curSid);
      })();
    };
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", onVisible);
    return () => { document.removeEventListener("visibilitychange", onVisible); window.removeEventListener("focus", onVisible); };
  }, [activeSupportedRef, getActiveRun, refreshQueue, refreshSessions]);

  const clearBoundTodo = useCallback(() => {
    if (!canUnbindTodo) return;
    setTodoId(undefined); setTodoTitle(undefined); setTodoDomain(undefined);
    if (isNewDraftRef.current) { setSessionDomain("all"); sessionDomainRef.current = "all"; }
  }, [canUnbindTodo]);

  const ensureDefaultSession = useCallback(() => {
    void refreshSessions();
    if (!blankStateRef.current) return;
    detachCurrentStream();
    clearBoundTodo();
    void loadSession(MAIN_SESSION_ID);
  }, [clearBoundTodo, detachCurrentStream, loadSession, refreshSessions]);

  const launch = useCallback((target: AskZenoTarget) => {
    const key = `${target.domain}|${target.todoId ?? ""}|${target.nonce ?? 0}`;
    if (target.nonce && key === lastLaunchKeyRef.current) return;
    lastLaunchKeyRef.current = key;
    closeTopic();
    const curSid = sessionIdRef.current;
    const busyNow = Boolean(abortRef.current);
    const domainLocked = Boolean(curSid && curSid !== MAIN_SESSION_ID && !isNewDraftRef.current && sessionDomainRef.current !== target.domain && messagesRef.current.length > 0);
    if (busyNow || domainLocked) {
      const nextSid = createNewSession({ domain: target.domain, todoId: target.todoId, todoTitle: target.title, blank: Boolean(target.initialPrompt) });
      if (busyNow) onToast(askCtlText().launchedInNewChat);
      if (target.initialPrompt) {
        void sendMessageRef.current(target.initialPrompt, { sessionIdOverride: nextSid, domainOverride: target.domain, todoIdOverride: target.todoId });
      }
      return;
    }
    setTodoId(target.todoId); setTodoTitle(target.todoId ? target.title : undefined); setTodoDomain(target.todoId ? target.domain : undefined);
    void (async () => {
      const useSid = curSid ?? MAIN_SESSION_ID;
      if (!curSid) await loadSession(MAIN_SESSION_ID, { attach: !target.initialPrompt });
      if (target.initialPrompt) {
        void sendMessageRef.current(target.initialPrompt, {
          sessionIdOverride: useSid, domainOverride: target.domain, todoIdOverride: target.todoId,
        });
      }
    })();
  }, [closeTopic, createNewSession, loadSession, onToast, sendMessageRef]);

  /** Sends the work of this chat to a child topic, which starts at once. */
  const handoffToSession = useCallback(async (messageId: string): Promise<boolean> => {
    const targetSid = runSessionRef.current ?? sessionIdRef.current ?? MAIN_SESSION_ID;
    try {
      const res = await handoffChatToSession(targetSid);
      if (!res.ok) { onToast(res.error || askCtlText().handoffFailed, { tone: "error" }); return false; }
      setMessages((prev) => prev.map((x) => (x.id === messageId ? { ...x, handedOff: true } : x)));
      onToast(askCtlText().handoffDone);
      void refreshSessions();
      if (abortRef.current) reloadAfterRunRef.current = true; else void loadSessionRef.current(targetSid, { attach: false });
      return true;
    } catch (err) {
      onToast(errMsg(err, askCtlText().handoffFailed), { tone: "error" });
      return false;
    }
  }, [onToast, refreshSessions]);

  const decidePermission = useCallback(async (
    requestId: string,
    decision: ChatPermissionDecision,
    extra?: { answers?: Record<string, string>; reason?: string },
  ) => {
    const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
    const setStatus = (status: AskPermission["status"]) =>
      setMessages((prev) => prev.map((m) => m.permissions?.some((p) => p.request_id === requestId)
        ? { ...m, permissions: m.permissions.map((p) => (p.request_id === requestId ? { ...p, status } : p)) } : m));
    setStatus("deciding");
    try {
      await decideChatPermission({ session_id: targetSid, request_id: requestId, decision, ...extra });
      void refreshSessions();
    } catch (err) {
      setStatus("expired"); onToast(errMsg(err, askCtlText().approvalFailed), { tone: "error" });
    }
  }, [onToast, refreshSessions]);

  const updateDraft = useCallback((next: Draft) => {
    setMessages((p) => replaceMessageItem(p, "drafts", next));
  }, []);

  return {
    sessions, unreadIds, isNewDraft, canUnbindTodo,
    selectSession, createNewSession, deleteSession, renameSession, pinSession, setSessionUnread, refreshSessions, enterView,
    activeDomain, sessionId, todoId, todoTitle, messages, hasOlder: currentSessionId === MAIN_SESSION_ID && archivedCount > 0 && historyCursor !== null, loadingOlder, loadOlder, updateDraft,
    ensureDefaultSession, input, setInput, attachments, addFiles, removeAttachment, takeAttachments, streaming, sendMessage, stopStreaming, stopBackgroundRun,
    queue, queueSupported, queueAction, queueMessage, removeQueued, moveQueued, sendQueuedNow, resumeQueue, steerMessage,
    edit: edit?.target, cancelEdit,
    editQueued: (id: string) => editQueued(queue, currentSessionId, id, nextAttachmentKey),
    editMessage: (id: string) => editSent(messages, id),
    submitEdit: () => submitEdit({ running: abortRef.current !== null, saveQueued, sendMessage, returnToComposer }),
    handoffToSession, syncSubagents, topics,
    clearBoundTodo, decidePermission, launch, engines, enginePref, chooseEnginePref,
    refreshEngines, chatPermissionMode: engines?.chat_permission_mode ?? "full_access", savingPermissionMode, setChatPermissionMode,
  };
}

export type AskZenoController = ReturnType<typeof useAskZeno>;
