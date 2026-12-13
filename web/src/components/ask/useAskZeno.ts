import { useCallback, useEffect, useRef, useState } from "react";
import {
  attachAskZeno, cancelAskZeno, decideChatPermission, enqueueChatMessage, fetchActiveChatRun, fetchChatEngines, fetchChatQueue,
  fetchMainChatSession, handoffChatToSession, isMissingRoute, removeChatQueueItem, resumeChatQueue, steerAskZeno, streamAskZeno,
  updateChatPermissionMode, uploadChatAttachment,
} from "../../api";
import { brainConfigChanged } from "../../configBus";
import { tr } from "../../i18n";
import type {
  ActionProposal, ChatActiveRun, ChatAttachmentMeta, ChatEngineOption, ChatEnginePref, ChatEngines, ChatPermissionDecision,
  ChatPermissionMode, ChatPermissionRequestEvent, ChatPermissionStatus, ChatQueue, ChatRecord, ChatRunOrigin, ChatSession,
  ChatSteerResult, ChatSteerStatus, ChatStreamFrame, ChatToolRecord, ChatTriageRef, DomainId, DomainScope, Draft, TaskGroupView, TokenUsage,
} from "../../types";
import { errMsg, readJsonStorage, writeJsonStorage } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import {
  CHAT_IMAGE_MIMES, admitAttachments, attachmentUrl, checkAttachmentFile, joinDraftText, toAskAttachments,
  isReadyAttachment, type AskAttachment, type ComposerAttachment, type ReadyAttachment,
} from "./chatAttachments";
import { ChatImageError, prepareChatImage } from "./chatImages";
import { extractChoice } from "./choice";

export interface AskZenoTarget { domain: DomainScope; todoId?: string; title?: string; initialPrompt?: string; nonce?: number; }
export interface AskPermission extends ChatPermissionRequestEvent { expiresAt: number; status: "pending" | "deciding" | ChatPermissionStatus; }
/** A message inserted into a running reply: `pending` (插入中…) until the engine takes it, then drawn at char offset `at`. */
export interface AskSteer { key: string; text: string; status: "pending" | "delivered"; at?: number; }
/** What Enter does while a reply is running: insert into it (default) or add it to the server queue; ⌘/Ctrl+Enter does the other. */
export type SteerMode = "steer" | "queue";
/** The server flagged the running reply as heavy (≥15 tool steps): offer to hand it to a task session. */
export interface AskHeavy { steps: number; elapsedSeconds: number; dismissed?: boolean; handedOff?: boolean; }
export interface AskMessage {
  id: string; role: "user" | "assistant" | "system_event"; content: string; at: string;
  attachments?: AskAttachment[]; engine?: string; model?: string; chatPermissionMode?: ChatPermissionMode;
  toolCalls?: ChatToolRecord[]; proposals?: ActionProposal[]; drafts?: Draft[]; permissions?: AskPermission[];
  /** Task groups drafted in this reply (whole-group approval). */
  taskGroups?: TaskGroupView[];
  durationSeconds?: number; usage?: TokenUsage; status: "running" | "done" | "error"; errorText?: string;
  busySessionId?: string; channel?: string; eventKind?: string; eventDomain?: string; eventRef?: string; triage?: ChatTriageRef;
  steers?: AskSteer[];
  /** Who started a reattached run (user bubble hint); `runDomain`: the run's domain from `run_started` / `meta`. */
  origin?: ChatRunOrigin; runDomain?: DomainScope; heavy?: AskHeavy;
}
export interface UseAskZenoOptions { onToast: ToastFn; }
/** How a `sendMessage` call ended. */
export interface SendOptions {
  domainOverride?: DomainScope; todoIdOverride?: string; enginePrefOverride?: ChatEnginePref | null;
  /** Uploaded composer attachments; handed back to the strip if the server rejects the turn before accepting it. */
  attachments?: ReadyAttachment[];
  /** Text came from the composer: merge it back into the composer when the turn is rejected. */
  restoreText?: boolean;
}
export type SendOutcome = "done" | "cancelled" | "failed" | "aborted" | "skipped";
export type HandoffResult = "ok" | "need_domain" | "failed";

export const MAIN_SESSION_ID = "main";
const ENGINE_PREF_KEY = "zeno.ask.enginePref";
const STEER_MODE_KEY = "zeno.ask.steerMode";
/** Toast / inline-error copy, read at call time so it follows the active locale. */
const T = () => tr().ask.ctl;
/** Backoff between re-attach attempts after a live stream drops (reset whenever a re-attach delivers new frames). */
const RECONNECT_DELAYS = [400, 1000, 2000, 4000];
const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

const toBubbleAttachment = (a: ReadyAttachment): AskAttachment =>
  ({ id: a.meta.id, name: a.meta.name || a.name, url: attachmentUrl(MAIN_SESSION_ID, a.meta.id), kind: a.meta.kind, size: a.meta.size });
const abortError = () => new DOMException("aborted", "AbortError");
const isAbort = (err: unknown) => err instanceof DOMException && err.name === "AbortError";

function upsertBy<T>(existing: T[] | undefined, incoming: T[], key: (x: T) => string): T[] {
  const list = [...(existing ?? [])];
  for (const item of incoming) {
    const idx = list.findIndex((x) => key(x) === key(item));
    if (idx === -1) list.push(item); else list[idx] = item;
  }
  return list;
}
const upsertById = <T extends { id: string }>(existing: T[] | undefined, incoming: T[]) => upsertBy(existing, incoming, (x) => x.id);

function upsertToolCall(
  existing: ChatToolRecord[],
  d: { id?: string; name: string; status: string; ok?: boolean; summary?: string; arguments?: Record<string, unknown> },
): ChatToolRecord[] {
  const running = d.status === "running";
  const status: ChatToolRecord["status"] = running ? "running" : d.ok === false ? "error" : "complete";
  const idx = running
    ? (d.id ? existing.findIndex((t) => t.id === d.id) : -1)
    : existing.findIndex((t) => (d.id ? t.id === d.id : t.name === d.name && t.status === "running"));
  if (idx === -1) return [...existing, { id: d.id || `${d.name}-${existing.length + 1}`, name: d.name, status, summary: d.summary, arguments: d.arguments }];
  const next = [...existing], prev = next[idx];
  next[idx] = { ...prev, name: d.name || prev.name, status, summary: d.summary ?? prev.summary, arguments: d.arguments && Object.keys(d.arguments).length ? d.arguments : prev.arguments };
  return next;
}

const finalizeTurn = (cur: AskMessage, patch: Partial<AskMessage>, toolDoneStatus: ChatToolRecord["status"]): AskMessage => ({
  ...cur, ...patch,
  permissions: (cur.permissions ?? []).map((p) => (p.status === "pending" || p.status === "deciding" ? { ...p, status: "expired" } : p)),
  toolCalls: (cur.toolCalls ?? []).map((tc) => (tc.status === "running" ? { ...tc, status: toolDoneStatus } : tc)),
});
/** The owner aborted the stream: keep the partial reply with a stopped marker. */
const abortedTurn = (cur: AskMessage): AskMessage =>
  finalizeTurn(cur, { status: "done", content: cur.content ? `${cur.content}\n\n${T().cancelledMarker}` : T().cancelledMarker }, "pending");

const recordToMessage = (s: ChatSession, m: ChatRecord, idx: number): AskMessage => ({
  id: `${s.id}-${idx}`, role: m.role, content: m.content, at: m.at, attachments: toAskAttachments(s.id, m.attachments), engine: m.engine, model: m.model,
  toolCalls: m.tool_calls, proposals: m.proposals, drafts: m.drafts?.length ? m.drafts : undefined, taskGroups: m.task_groups?.length ? m.task_groups : undefined,
  durationSeconds: m.duration_seconds, usage: m.usage, channel: m.channel, eventKind: m.event_kind, eventDomain: m.event_domain, eventRef: m.event_ref, triage: m.triage,
  // Stored content already ends with the "⚠️ 本轮未完成" line, so no separate errorText.
  status: m.error ? "error" : "done",
});

/** Steer records sit between a turn's user and assistant records; they fold into that reply as inline markers. */
const recordsToMessages = (s: ChatSession): AskMessage[] => {
  const out: AskMessage[] = [];
  let steers: Array<[ChatRecord, number]> = [];
  (s.messages ?? []).forEach((m, idx) => {
    if (m.role === "user" && m.steer) { steers.push([m, idx]); return; }
    if (m.role === "assistant" && steers.length) {
      out.push({ ...recordToMessage(s, m, idx), steers: steers.map(([r, i]) => ({ key: `${s.id}-${i}`, text: r.content, status: "delivered", at: r.steer_at ?? 0 })) });
    } else {
      // An orphan (its reply was trimmed away) shows as an ordinary user message.
      out.push(...steers.map(([r, i]) => recordToMessage(s, r, i)), recordToMessage(s, m, idx));
    }
    steers = [];
  });
  out.push(...steers.map(([r, i]) => recordToMessage(s, r, i)));
  return out;
};

/** Client-side bookkeeping for one run's steers (`sending`: POST in flight; `pending`: accepted, not yet consumed). */
interface RunSteer { key: string; text: string; id?: string; state: "sending" | "pending" | "delivered" | "settled"; }
interface RunSteers { asstId: string; list: RunSteer[]; early: Map<string, { status: ChatSteerStatus; at?: number }>; finished: boolean; }
/**
 * One streamed run (a console send or a re-attached run) as the shared frame handler sees it. `lastSeq` is the highest
 * frame seen (re-attach resumes after it); `attached`: the run was picked up via `/api/chat/attach`, not started here.
 */
interface RunState {
  ctrl: AbortController; asstId: string; userId: string; session: string; attached: boolean; lastSeq: number;
  accepted: boolean; completed: boolean; noActiveRun: boolean; busy: boolean; outcome: SendOutcome; steers: RunSteers;
}
const newRun = (ctrl: AbortController, asstId: string, userId: string, session: string, attached: boolean): RunState => ({
  ctrl, asstId, userId, session, attached, lastSeq: 0, accepted: false, completed: false, noActiveRun: false, busy: false, outcome: "failed",
  steers: { asstId, list: [], early: new Map(), finished: false },
});

/** A queued item's stored attachment, back as a ready composer item (for 编辑). */
const queuedToComposer = (meta: ChatAttachmentMeta, key: string): ReadyAttachment => {
  const kind = meta.kind === "file" ? "file" : "image";
  return {
    key, name: meta.name, kind, size: meta.size, status: "ready",
    previewUrl: kind === "image" ? attachmentUrl(MAIN_SESSION_ID, meta.id) : undefined, meta: { ...meta, kind },
  };
};
const normalizeQueue = (q: ChatQueue | null | undefined): ChatQueue | null =>
  q && typeof q === "object" ? { items: Array.isArray(q.items) ? q.items : [], paused: Boolean(q.paused), pause_reason: q.pause_reason ?? null } : null;

const readSteerMode = (): SteerMode => (readJsonStorage<unknown>(STEER_MODE_KEY, "steer") === "queue" ? "queue" : "steer");

export const effortAllowed = (opt: ChatEngineOption, model: string): boolean =>
  opt.efforts.length > 0 && !(opt.effort_needs_model && !model) && !(opt.no_effort_models ?? []).includes(model);

export const findEngineOption = (engines: ChatEngines | null, pref: ChatEnginePref | null) =>
  engines && pref ? engines.options.find((o) => o.engine === pref.engine && o.provider === pref.provider) : undefined;

function normalizeEnginePref(raw: unknown, engines: ChatEngines | null): ChatEnginePref | null {
  if (!engines || !raw || typeof raw !== "object") return null;
  const p = raw as Partial<ChatEnginePref>;
  const opt = engines.options.find((o) => o.engine === p.engine && (o.provider === p.provider || (o.engine === "fast_brain" && !p.provider)));
  if (!opt) return null;
  const model = typeof p.model === "string" && opt.models.includes(p.model) ? p.model : "";
  const effort = typeof p.effort === "string" && opt.efforts.includes(p.effort) && effortAllowed(opt, model) ? p.effort : "";
  return { engine: opt.engine, provider: opt.provider, model, effort };
}

function initialEnginePref(engines: ChatEngines | null): ChatEnginePref | null {
  if (!engines) return null;
  const first = engines.options[0];
  return normalizeEnginePref(readJsonStorage<unknown>(ENGINE_PREF_KEY, null), engines)
    ?? normalizeEnginePref(engines.default, engines)
    ?? (first ? { engine: first.engine, provider: first.provider, model: "", effort: "" } : null);
}

const groupKey = (v: TaskGroupView) => v.group.id;
const upsertGroups = (existing: TaskGroupView[] | undefined, incoming: TaskGroupView[]) => upsertBy(existing, incoming, groupKey);

const replaceMessageItem = <K extends "proposals" | "drafts">(list: AskMessage[], key: K, item: NonNullable<AskMessage[K]>[number]) =>
  list.map((m) => {
    const arr = m[key] as Array<{ id: string }> | undefined;
    return arr?.some((x) => x.id === item.id) ? { ...m, [key]: arr.map((x) => (x.id === item.id ? item : x)) } : m;
  });

export function useAskZeno({ onToast }: UseAskZenoOptions) {
  const [todoId, setTodoId] = useState<string | undefined>();
  const [todoTitle, setTodoTitle] = useState<string | undefined>();
  const [todoDomain, setTodoDomain] = useState<DomainScope | undefined>();
  const [sessionId, setSessionId] = useState<string | undefined>();
  const [messages, setMessages] = useState<AskMessage[]>([]);
  const [rollingSummary, setRollingSummary] = useState<string | undefined>();
  const [archivedCount, setArchivedCount] = useState(0);
  const [input, setInput] = useState("");
  const [attachments, setAttachments] = useState<ComposerAttachment[]>([]);
  // Server-side queue of the main session (null until fetched / on an older backend); `queueAction`: item id or "resume" in flight.
  const [queue, setQueueState] = useState<ChatQueue | null>(null);
  const [queueSupported, setQueueSupported] = useState(true);
  const [queueAction, setQueueAction] = useState<string | null>(null);
  const [streaming, setStreaming] = useState(false);
  const [engines, setEngines] = useState<ChatEngines | null>(null);
  const [enginePref, setEnginePref] = useState<ChatEnginePref | null>(null);
  const [savingPermissionMode, setSavingPermissionMode] = useState(false);
  const [steerMode, setSteerModeState] = useState<SteerMode>(readSteerMode);

  const savingPermissionRef = useRef(false);
  const attachmentsRef = useRef<ComposerAttachment[]>([]);
  attachmentsRef.current = attachments;
  const attachSeqRef = useRef(1);
  const uploadCtrlsRef = useRef(new Map<string, AbortController>());
  const queueRef = useRef<ChatQueue | null>(null);
  const queueReqRef = useRef(0);
  // false once the backend answered 404 for the queue / run-reattach routes (older build): those features stay off silently.
  const queueSupportedRef = useRef(true);
  const activeSupportedRef = useRef(true);
  const pollingRef = useRef(false);
  const checkingActiveRef = useRef(false);
  const lastFocusCheckRef = useRef(0);
  // Bubble ids of the run being streamed right now: a session reload keeps them instead of wiping the live reply.
  const liveIdsRef = useRef(new Set<string>());
  const reloadAfterRunRef = useRef(false);
  const sessionIdRef = useRef<string | undefined>(sessionId);
  sessionIdRef.current = sessionId;
  const mountedRef = useRef(true);
  // Local object URLs only back composer image previews until the upload lands (then the server URL takes over);
  // each is revoked when its item is discarded / swapped, and any still alive are revoked on unmount.
  const ownedUrlsRef = useRef(new Set<string>());
  const makeUrl = (blob: Blob) => { const url = URL.createObjectURL(blob); ownedUrlsRef.current.add(url); return url; };
  const revokeUrl = (url: string | undefined) => { if (url && ownedUrlsRef.current.delete(url)) URL.revokeObjectURL(url); };
  const enginesRef = useRef<ChatEngines | null>(null);
  const msgSeqRef = useRef(1);
  const selectReqRef = useRef(0);
  const abortRef = useRef<AbortController | null>(null);
  const runSessionRef = useRef<string | undefined>(undefined);
  const pendingCancelRef = useRef<Promise<boolean> | null>(null);
  const lastLaunchKeyRef = useRef("");
  const runSteersRef = useRef<RunSteers | null>(null);
  const steerSeqRef = useRef(1);
  const messagesRef = useRef<AskMessage[]>(messages);
  messagesRef.current = messages;
  const blankStateRef = useRef(true);
  blankStateRef.current = !sessionId && messages.length === 0 && !todoId && !streaming;

  const activeDomain: DomainScope = todoId && todoDomain ? todoDomain : "all";

  const refreshEngines = useCallback(async () => {
    try {
      const res = await fetchChatEngines();
      const next: ChatEngines = { default: res.default ?? null, options: res.options ?? [], chat_permission_mode: res.chat_permission_mode === "full_access" ? "full_access" : "review" };
      enginesRef.current = next;
      setEngines(next);
      setEnginePref((prev) => normalizeEnginePref(prev, next) ?? initialEnginePref(next));
    } catch { /* non-fatal */ }
  }, []);

  useEffect(() => { void refreshEngines(); }, [refreshEngines]);
  useEffect(() => brainConfigChanged.on(() => { void refreshEngines(); }), [refreshEngines]);
  useEffect(() => { mountedRef.current = true; return () => { mountedRef.current = false; abortRef.current?.abort(); }; }, []);
  useEffect(() => () => { for (const c of uploadCtrlsRef.current.values()) c.abort(); uploadCtrlsRef.current.clear(); }, []);
  useEffect(() => () => { for (const url of ownedUrlsRef.current) URL.revokeObjectURL(url); ownedUrlsRef.current.clear(); }, []);

  const setChatPermissionMode = useCallback(async (nextMode: ChatPermissionMode): Promise<boolean> => {
    if (savingPermissionRef.current) return false;
    savingPermissionRef.current = true; setSavingPermissionMode(true);
    try {
      const res = await updateChatPermissionMode(nextMode);
      if (res.ok && res.mode) {
        const mode = res.mode;
        setEngines((prev) => {
          const next: ChatEngines = prev ? { ...prev, chat_permission_mode: mode } : { default: null, options: [], chat_permission_mode: mode };
          enginesRef.current = next;
          return next;
        });
        brainConfigChanged.emit("ask");
        onToast(T().permSwitched(mode === "full_access"));
        return true;
      }
      onToast(res.error || T().permSwitchFailed);
      return false;
    } catch (err) {
      onToast(errMsg(err, T().permSwitchFailed));
      return false;
    } finally {
      savingPermissionRef.current = false; setSavingPermissionMode(false);
    }
  }, [onToast]);

  const updateAttachments = useCallback((fn: (list: ComposerAttachment[]) => ComposerAttachment[]) => {
    attachmentsRef.current = fn(attachmentsRef.current);
    setAttachments(fn);
  }, []);

  /** Downscales (images only) and uploads one composer item; on failure the item is dropped with the server's message. */
  const uploadOne = useCallback(async (key: string, file: File, prepare: boolean) => {
    const ctrl = new AbortController();
    uploadCtrlsRef.current.set(key, ctrl);
    const alive = () => !ctrl.signal.aborted && attachmentsRef.current.some((a) => a.key === key);
    let name = file.name || tr().ask.attach.file;
    try {
      let blob: Blob = file;
      if (prepare) {
        const img = await prepareChatImage(file);
        if (!alive()) return;
        blob = img.blob; name = img.name;
        updateAttachments((list) => list.map((a) => (a.key === key ? { ...a, name, size: img.size, status: "uploading" } : a)));
      }
      const meta = await uploadChatAttachment(MAIN_SESSION_ID, name, blob, ctrl.signal);
      if (!alive()) return;
      const localUrl = attachmentsRef.current.find((a) => a.key === key)?.previewUrl;
      const previewUrl = meta.kind === "image" ? attachmentUrl(MAIN_SESSION_ID, meta.id) : undefined;
      updateAttachments((list) => list.map((a) => (a.key === key ? { ...a, name: meta.name || name, size: meta.size, kind: meta.kind, status: "ready", meta, previewUrl } : a)));
      // Let the thumbnail switch to the server copy before dropping the local preview.
      if (localUrl) setTimeout(() => revokeUrl(localUrl), 2000);
    } catch (err) {
      if (ctrl.signal.aborted || !attachmentsRef.current.some((a) => a.key === key)) return; // removed by the owner
      revokeUrl(attachmentsRef.current.find((a) => a.key === key)?.previewUrl);
      updateAttachments((list) => list.filter((a) => a.key !== key));
      onToast(err instanceof ChatImageError ? err.message : errMsg(err, T().uploadFailed(name)));
    } finally {
      if (uploadCtrlsRef.current.get(key) === ctrl) uploadCtrlsRef.current.delete(key);
    }
  }, [onToast, updateAttachments]);

  /** Adds pasted / dropped / picked images and documents to the composer, uploading each in the background. */
  const addFiles = useCallback((files: File[]) => {
    if (!files.length) return;
    const valid: Array<{ file: File; kind: ComposerAttachment["kind"] }> = [];
    const errors: string[] = [];
    for (const file of files) {
      const check = checkAttachmentFile(file);
      if (check.ok) valid.push({ file, kind: check.kind }); else errors.push(check.error);
    }
    const { accepted, notice } = admitAttachments(attachmentsRef.current, valid.map((v) => v.kind));
    if (errors.length) onToast(errors.length > 1 ? T().moreErrors(errors[0], errors.length - 1) : errors[0]);
    if (notice) onToast(notice);
    const batch = accepted.map((i) => {
      const { file, kind } = valid[i];
      const prepare = kind === "image" && CHAT_IMAGE_MIMES.includes(file.type);
      const item: ComposerAttachment = {
        key: `att-${attachSeqRef.current++}`, kind, name: file.name || (kind === "image" ? tr().ask.attach.image : tr().ask.attach.file), size: file.size,
        status: prepare ? "processing" : "uploading", previewUrl: kind === "image" ? makeUrl(file) : undefined,
      };
      return { item, file, prepare };
    });
    if (!batch.length) return;
    updateAttachments((list) => [...list, ...batch.map((b) => b.item)]);
    for (const { item, file, prepare } of batch) void uploadOne(item.key, file, prepare);
  }, [onToast, updateAttachments, uploadOne]);

  const removeAttachment = useCallback((key: string) => {
    uploadCtrlsRef.current.get(key)?.abort();
    revokeUrl(attachmentsRef.current.find((a) => a.key === key)?.previewUrl);
    updateAttachments((list) => list.filter((a) => a.key !== key));
  }, [updateAttachments]);
  /** Puts already-uploaded attachments back in front of the strip. Caps are not enforced here (nothing is ever dropped);
   *  an over-cap composer is refused at send time instead. */
  const restoreAttachments = useCallback((items: ReadyAttachment[]) => {
    if (!items.length) return;
    updateAttachments((list) => [...items, ...list.filter((a) => !items.some((b) => b.key === a.key))]);
  }, [updateAttachments]);
  /** Clears the composer strip and returns its uploaded items (callers only take once nothing is still uploading). */
  const takeAttachments = useCallback((): ReadyAttachment[] => {
    const ready = attachmentsRef.current.filter(isReadyAttachment);
    updateAttachments(() => []);
    return ready;
  }, [updateAttachments]);
  /** Merges content that never got sent back into the composer (a refused send / queue item, or a queued message taken
   *  back to edit), ahead of whatever is being typed now. */
  const returnToComposer = useCallback((text: string, items: ReadyAttachment[]) => {
    restoreAttachments(items);
    if (text) setInput((prev) => joinDraftText(text, prev));
  }, [restoreAttachments]);

  // ---- Server queue (POST /api/chat/queue …); refetched on load, after done / error and after each mutation ----
  const applyQueue = useCallback((next: ChatQueue | null) => {
    queueReqRef.current++;
    const q = normalizeQueue(next);
    queueRef.current = q; setQueueState(q);
  }, []);
  const markQueueUnsupported = useCallback(() => {
    queueSupportedRef.current = false; setQueueSupported(false);
    queueRef.current = null; setQueueState(null);
  }, []);
  const refreshQueue = useCallback(async (): Promise<ChatQueue | null> => {
    if (!queueSupportedRef.current) return null;
    const req = ++queueReqRef.current;
    try {
      const { queue: q } = await fetchChatQueue(MAIN_SESSION_ID);
      const next = normalizeQueue(q);
      // A newer fetch / mutation already landed: keep its answer.
      if (req === queueReqRef.current) { queueRef.current = next; setQueueState(next); }
      return next;
    } catch (err) {
      if (isMissingRoute(err)) markQueueUnsupported();
      return null;
    }
  }, [markQueueUnsupported]);
  /** The main session's running turn (any origin), or null; an older backend (404) turns reattach off for good. */
  const getActiveRun = useCallback(async (): Promise<ChatActiveRun | null> => {
    if (!activeSupportedRef.current) return null;
    try {
      const res = await fetchActiveChatRun(MAIN_SESSION_ID);
      return res.run && typeof res.run === "object" && res.run.run_id ? res.run : null;
    } catch (err) {
      if (isMissingRoute(err)) activeSupportedRef.current = false;
      return null;
    }
  }, []);

  // Cross-calls between the run plumbing below (attach ↔ reload ↔ active check) go through refs to the latest closures.
  const attachActiveRef = useRef<(run: ChatActiveRun) => Promise<void>>(async () => {});
  const loadMainRef = useRef<(opts?: { attach?: boolean }) => Promise<ChatEnginePref | null>>(async () => null);
  const checkActiveRef = useRef<() => Promise<void>>(async () => {});

  /**
   * After a run ends with items still queued (and not paused), the server dispatcher starts the next one: poll
   * `/api/chat/active` (1s, up to ~10s) and attach to it as soon as it appears.
   */
  const pollForDispatch = useCallback(async () => {
    if (pollingRef.current || !activeSupportedRef.current) return;
    pollingRef.current = true;
    try {
      let emptySeen = 0;
      for (let i = 0; i < 10; i++) {
        await sleep(1000);
        if (!mountedRef.current || abortRef.current) return;
        const run = await getActiveRun();
        if (!mountedRef.current || abortRef.current) return;
        if (run) { void attachActiveRef.current(run); return; }
        const q = await refreshQueue();
        if (!q || q.paused) return;
        // The dispatcher may take the item out just before its run shows up: give it one more look.
        if (!q.items.length && ++emptySeen >= 2) return;
      }
    } finally {
      pollingRef.current = false;
    }
  }, [getActiveRun, refreshQueue]);
  const afterRunEnded = useCallback(async () => {
    const q = await refreshQueue();
    if (q && q.items.length && !q.paused) void pollForDispatch();
  }, [refreshQueue, pollForDispatch]);

  /**
   * Adds a message to the server queue (sent in order after the running reply). On refusal the text and attachments go
   * back into the composer; an older backend without the queue answers with a toast.
   */
  const queueMessage = useCallback(async (text: string, items: ReadyAttachment[]): Promise<boolean> => {
    const giveBack = () => returnToComposer(text, items);
    if (!queueSupportedRef.current) { onToast(T().queueUnsupported); giveBack(); return false; }
    try {
      const { queue: q } = await enqueueChatMessage({
        session_id: MAIN_SESSION_ID, text, domain: activeDomain,
        ...(items.length ? { attachment_ids: items.map((a) => a.meta.id) } : {}), ...(todoId ? { todo_id: todoId } : {}),
      });
      applyQueue(q);
      return true;
    } catch (err) {
      if (isMissingRoute(err)) { markQueueUnsupported(); onToast(T().queueUnsupported); }
      else onToast(errMsg(err, T().queueFailed));
      giveBack();
      return false;
    }
  }, [activeDomain, todoId, applyQueue, markQueueUnsupported, onToast, returnToComposer]);
  /** Removes one queued item; `edit` also puts its text / attachments back into the composer. */
  const removeQueued = useCallback(async (id: string, edit = false) => {
    const item = queueRef.current?.items.find((x) => x.id === id);
    if (!item) return;
    setQueueAction(id);
    try {
      const { queue: q } = await removeChatQueueItem(MAIN_SESSION_ID, id);
      applyQueue(q);
      if (edit) returnToComposer(item.text, (item.attachments ?? []).map((a) => queuedToComposer(a, `att-${attachSeqRef.current++}`)));
    } catch (err) {
      onToast(errMsg(err, edit ? T().editQueuedFailed : T().deleteQueuedFailed));
      void refreshQueue();
    } finally {
      setQueueAction((cur) => (cur === id ? null : cur));
    }
  }, [applyQueue, onToast, refreshQueue, returnToComposer]);
  const editQueued = useCallback((id: string) => removeQueued(id, true), [removeQueued]);
  /** Clears a pause (or nudges an idle queue): the server dispatches the next item when nothing is running. */
  const resumeQueue = useCallback(async () => {
    setQueueAction("resume");
    try {
      const { queue: q } = await resumeChatQueue(MAIN_SESSION_ID);
      applyQueue(q);
      void pollForDispatch();
    } catch (err) {
      onToast(errMsg(err, T().resumeFailed));
      void refreshQueue();
    } finally {
      setQueueAction((cur) => (cur === "resume" ? null : cur));
    }
  }, [applyQueue, onToast, pollForDispatch, refreshQueue]);

  const setSteerMode = useCallback((mode: SteerMode) => { setSteerModeState(mode); writeJsonStorage(STEER_MODE_KEY, mode); }, []);
  const patchSteer = useCallback((asstId: string, key: string, next: AskSteer | null) => setMessages((prev) => prev.map((m) => (m.id !== asstId ? m : {
    ...m, steers: next ? (m.steers ?? []).map((s) => (s.key === key ? next : s)) : (m.steers ?? []).filter((s) => s.key !== key),
  }))), []);
  /**
   * Settles one steer: `delivered` pins the marker at its offset (re-applied with the final offset on `done`);
   * `deferred` / `queue` moves the text to the server queue (sent after a clean turn); `dropped` returns it to the composer.
   */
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
    if (status === "dropped") {
      returnToComposer(steer.text, []);
      onToast(note ?? T().steerUndelivered);
      return;
    }
    void queueMessage(steer.text, []).then((ok) => {
      if (ok && (note || status === "deferred")) onToast(note ?? T().steerDeferred);
    });
  }, [onToast, patchSteer, queueMessage, returnToComposer]);
  const applySteerEvent = useCallback((run: RunSteers, id: string, status: ChatSteerStatus, at?: number) => {
    const steer = run.list.find((s) => s.id === id);
    // The SSE event can beat the POST response; it is applied once the id is known.
    if (!steer) { run.early.set(id, { status, at }); return; }
    resolveSteer(run, steer, status, at);
  }, [resolveSteer]);
  /** The running reply already asks the owner to confirm something: a restart must not lose it, so queue instead. */
  const replyNeedsOwner = useCallback((asstId: string) => {
    const m = messagesRef.current.find((x) => x.id === asstId);
    if (!m) return false;
    return Boolean(m.proposals?.length || m.taskGroups?.length || m.drafts?.length || m.permissions?.some((p) => p.status === "pending" || p.status === "deciding")
      || extractChoice(m.content, false).choice);
  }, []);

  const chooseEnginePref = useCallback((pref: ChatEnginePref) => { setEnginePref(pref); writeJsonStorage(ENGINE_PREF_KEY, pref); }, []);

  /** Owner stop (works for a re-attached run too): cancels the run on the server — which pauses the queue — then drops the stream. */
  const stopStreaming = useCallback(() => {
    if (abortRef.current && runSessionRef.current) {
      const pending = cancelAskZeno(runSessionRef.current);
      pendingCancelRef.current = pending;
      void pending.finally(() => { if (pendingCancelRef.current === pending) pendingCancelRef.current = null; });
    }
    abortRef.current?.abort();
  }, []);

  // ---- Shared SSE frame handling: a console send and a re-attached run feed the same handler ----
  const applyFrame = useCallback((run: RunState, ev: ChatStreamFrame, giveBack: () => void) => {
    if (ev.seq !== undefined) {
      if (ev.seq <= run.lastSeq) return; // already applied before a re-attach
      run.lastSeq = ev.seq;
    }
    const patchAsst = (fn: (cur: AskMessage) => AskMessage) => setMessages((prev) => prev.map((m) => (m.id === run.asstId ? fn(m) : m)));
    const steers = run.steers;
    switch (ev.event) {
      case "run_started": {
        if (ev.data.session_id) run.session = ev.data.session_id;
        if (abortRef.current === run.ctrl) runSessionRef.current = run.session;
        const { origin, domain } = ev.data;
        if (domain) patchAsst((cur) => ({ ...cur, runDomain: domain }));
        if (origin) setMessages((prev) => prev.map((m) => (m.id === run.userId ? { ...m, origin } : m)));
        break;
      }
      case "meta": {
        run.accepted = true;
        run.session = ev.data.session_id;
        if (abortRef.current === run.ctrl) runSessionRef.current = ev.data.session_id;
        setSessionId(ev.data.session_id);
        if (ev.data.engine_notice && !run.attached) onToast(ev.data.engine_notice);
        const mp = ev.data.chat_permission_mode;
        if (mp && enginesRef.current?.chat_permission_mode !== mp) {
          setEngines((prev) => { if (!prev || prev.chat_permission_mode === mp) return prev; const n = { ...prev, chat_permission_mode: mp }; enginesRef.current = n; return n; });
        }
        patchAsst((cur) => ({ ...cur, engine: ev.data.engine, model: ev.data.model, chatPermissionMode: mp ?? cur.chatPermissionMode, runDomain: ev.data.domain ?? cur.runDomain }));
        break;
      }
      case "heavy":
        patchAsst((cur) => (cur.heavy ? cur : { ...cur, heavy: { steps: ev.data.steps, elapsedSeconds: ev.data.elapsed_seconds } }));
        break;
      case "tool": patchAsst((cur) => ({ ...cur, toolCalls: upsertToolCall(cur.toolCalls ?? [], ev.data) })); break;
      case "permission_request": {
        const req: AskPermission = { ...ev.data, expiresAt: Date.now() + (ev.data.expires_in_seconds || 300) * 1000, status: "pending" };
        patchAsst((cur) => ({ ...cur, permissions: [...(cur.permissions ?? []).filter((p) => p.request_id !== req.request_id), req] }));
        break;
      }
      case "permission_resolved":
        patchAsst((cur) => ({ ...cur, permissions: (cur.permissions ?? []).map((p) => (p.request_id === ev.data.request_id ? { ...p, status: ev.data.decision } : p)) }));
        break;
      case "proposal": patchAsst((cur) => ({ ...cur, proposals: upsertById(cur.proposals, [ev.data]) })); break;
      case "task_group": patchAsst((cur) => ({ ...cur, taskGroups: upsertGroups(cur.taskGroups, [ev.data]) })); break;
      case "draft": patchAsst((cur) => ({ ...cur, drafts: upsertById(cur.drafts, [ev.data]) })); break;
      case "delta": patchAsst((cur) => ({ ...cur, content: cur.content + ev.data.text })); break;
      case "steer": applySteerEvent(steers, ev.data.steer_id, ev.data.status, ev.data.steer_at); break;
      case "done": {
        run.completed = true;
        // Steers this tab never sent (another tab, or before a reload) still get their markers from the done frame.
        const foreign: AskSteer[] = [];
        for (const d of ev.data.steers ?? []) {
          if (steers.list.some((s) => s.id === d.steer_id)) applySteerEvent(steers, d.steer_id, "delivered", d.steer_at);
          else foreign.push({ key: `steer-${run.asstId}-${d.steer_id}`, text: d.text, status: "delivered", at: d.steer_at });
        }
        run.outcome = ev.data.cancelled ? "cancelled" : "done";
        if (ev.data.session_id) { run.session = ev.data.session_id; setSessionId(ev.data.session_id); }
        // Use the stored metas so the bubble matches what a reload shows.
        const stored = ev.data.session_id ? toAskAttachments(ev.data.session_id, ev.data.user_attachments) : undefined;
        if (stored) setMessages((prev) => prev.map((m) => (m.id === run.userId ? { ...m, attachments: stored } : m)));
        patchAsst((cur) => finalizeTurn(cur, {
          status: "done",
          content: typeof ev.data.full_text === "string" ? ev.data.full_text : cur.content,
          engine: ev.data.engine, model: ev.data.model, durationSeconds: ev.data.duration_seconds, usage: ev.data.usage,
          proposals: ev.data.proposals?.length ? upsertById(cur.proposals, ev.data.proposals) : cur.proposals,
          taskGroups: ev.data.task_groups?.length ? upsertGroups(cur.taskGroups, ev.data.task_groups) : cur.taskGroups,
          drafts: ev.data.drafts?.length ? upsertById(cur.drafts, ev.data.drafts) : cur.drafts,
          steers: foreign.length ? [...(cur.steers ?? []).filter((s) => !foreign.some((f) => f.key === s.key)), ...foreign] : cur.steers,
        }, "complete"));
        break;
      }
      case "error": {
        run.completed = true;
        // Re-attach found nothing running: the turn already ended (and was persisted) — the caller reloads the session.
        if (ev.data.code === "no_active_run") { run.noActiveRun = true; break; }
        const busy = ev.data.code === "session_busy";
        if (busy) run.busy = true;
        const errorText = busy ? T().sessionBusy : ev.data.error?.trim() || T().emptyReply;
        patchAsst((cur) => finalizeTurn(cur, { status: "error", errorText, busySessionId: busy ? MAIN_SESSION_ID : undefined }, "interrupted"));
        giveBack();
        onToast(errorText);
        break;
      }
    }
  }, [applySteerEvent, onToast]);

  /**
   * Streams one run through `open` (the /ask POST or an /attach), and when a live stream drops after frames with a seq
   * arrived, re-attaches from the last seq instead of failing. Returns normally when the run completed or could not be
   * resumed (`run.completed` tells which); throws AbortError when the owner aborted, and the first request's own errors.
   */
  const pumpRun = useCallback(async (run: RunState, open: (onEvent: (ev: ChatStreamFrame) => void) => Promise<void>, giveBack: () => void) => {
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
          return; // older backend: no re-attach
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

  /** Common tail of every run: release the shared streaming state, settle leftover steers, then sync session / queue. */
  const finishRun = useCallback((run: RunState) => {
    // A superseded run (a newer send already took over) must not flip the shared streaming flag off.
    const current = abortRef.current === run.ctrl;
    if (current) { abortRef.current = null; runSessionRef.current = undefined; setStreaming(false); }
    liveIdsRef.current.delete(run.userId); liveIdsRef.current.delete(run.asstId);
    // Accepted steers the server never settled (stop / error / lost stream) go back to the composer.
    run.steers.finished = true;
    for (const st of run.steers.list) if (st.state === "pending") resolveSteer(run.steers, st, "dropped");
    if (!current || !mountedRef.current) return;
    // The turn ended out of sight (lost stream), a re-attached run finished, or it was handed to a task session: show the stored turn.
    const reload = run.noActiveRun || reloadAfterRunRef.current || (run.attached && run.completed);
    reloadAfterRunRef.current = false;
    if (reload) void loadMainRef.current({ attach: false });
    if (run.busy) void checkActiveRef.current();
    void afterRunEnded();
  }, [afterRunEnded, resolveSteer]);

  const sendMessage = useCallback(async (rawText: string, opts?: SendOptions): Promise<SendOutcome> => {
    const text = rawText.trim(), items = opts?.attachments ?? [];
    // Attachment-only turns send empty text; the backend gives the engine a neutral "look at the attachment" instruction.
    if (!text && !items.length) return "skipped";
    if (pendingCancelRef.current) await pendingCancelRef.current;
    // Interrupt-and-restart: `replace` keeps the server queue running.
    if (abortRef.current && runSessionRef.current === MAIN_SESSION_ID) await cancelAskZeno(runSessionRef.current, "replace");
    abortRef.current?.abort();
    const ctrl = new AbortController();
    abortRef.current = ctrl;
    runSessionRef.current = MAIN_SESSION_ID;

    const seq = msgSeqRef.current++, nowIso = new Date().toISOString(), asstId = `asst-${seq}`, userId = `user-${seq}`;
    // Uploads already live on the server, so the optimistic bubble can point at the stored copies directly.
    const localAttachments: AskAttachment[] | undefined = items.length ? items.map(toBubbleAttachment) : undefined;
    setMessages((prev) => [
      ...prev.map((m) => (m.busySessionId ? { ...m, busySessionId: undefined } : m)),
      { id: userId, role: "user", content: text, at: nowIso, attachments: localAttachments, status: "done" },
      { id: asstId, role: "assistant", content: "", at: nowIso, toolCalls: [], status: "running" },
    ]);
    setStreaming(true);

    const patchAsst = (fn: (cur: AskMessage) => AskMessage) => setMessages((prev) => prev.map((m) => (m.id === asstId ? fn(m) : m)));
    const run = newRun(ctrl, asstId, userId, sessionId ?? MAIN_SESSION_ID, false);
    runSteersRef.current = run.steers;
    liveIdsRef.current.add(userId); liveIdsRef.current.add(asstId);
    // `meta` is only emitted once the backend has validated and stored the turn; any failure before it means the
    // owner's input never landed, so give the attachments (and text) back instead of losing them.
    const giveBack = () => {
      if (run.accepted) return;
      if (items.length) setMessages((prev) => prev.map((m) => (m.id === userId ? { ...m, attachments: undefined } : m)));
      if (opts?.restoreText) returnToComposer(text, items);
      else restoreAttachments(items);
    };

    try {
      await pumpRun(run, (onEvent) => streamAskZeno(
        {
          domain: opts?.domainOverride ?? activeDomain,
          message: text,
          todo_id: opts && "todoIdOverride" in opts ? opts.todoIdOverride : todoId,
          session_id: MAIN_SESSION_ID,
          ...(items.length ? { attachment_ids: items.map((a) => a.meta.id) } : {}),
          ...((opts && "enginePrefOverride" in opts ? opts.enginePrefOverride : enginePref) ?? {}),
        },
        onEvent,
        ctrl.signal,
      ), giveBack);

      if (run.noActiveRun) {
        // The run finished while the stream was down; the reload in finishRun replaces these bubbles with the stored turn.
        run.outcome = "done";
        patchAsst((cur) => finalizeTurn(cur, { status: "done" }, "complete"));
      } else if (!run.completed) {
        setSessionId(run.session);
        patchAsst((cur) => finalizeTurn(cur, { status: "error", errorText: cur.content ? T().streamCutPartial : T().streamEnded }, "interrupted"));
        giveBack();
        onToast(T().streamCut);
      }
    } catch (err) {
      if (isAbort(err)) {
        run.outcome = "aborted";
        patchAsst(abortedTurn);
      } else {
        const busy = (err as { data?: { code?: string } } | null)?.data?.code === "session_busy";
        if (busy) run.busy = true;
        const msg = busy ? T().sessionBusy : errMsg(err, T().askFailed);
        patchAsst((cur) => finalizeTurn(cur, { status: "error", errorText: msg, busySessionId: busy ? MAIN_SESSION_ID : undefined }, "error"));
        giveBack();
        onToast(msg);
      }
    } finally {
      finishRun(run);
    }
    return run.outcome;
  }, [activeDomain, todoId, sessionId, enginePref, onToast, restoreAttachments, returnToComposer, pumpRun, finishRun]);
  const sendMessageRef = useRef(sendMessage);
  sendMessageRef.current = sendMessage;

  /**
   * Inserts a text-only message into the running reply (mid-turn steering). Falls back by the server's answer:
   * `unsupported` (agy) interrupts and restarts with the text — unless the reply already waits on the owner, then it
   * queues; approval / permission / attachment / too-late refusals queue; nothing running sends normally.
   */
  const steerMessage = useCallback(async (text: string) => {
    const run = runSteersRef.current;
    if (!run || run.finished || !abortRef.current) { void sendMessageRef.current(text, { restoreText: true }); return; }
    const steer: RunSteer = { key: `steer-${steerSeqRef.current++}`, text, state: "sending" };
    run.list.push(steer);
    setMessages((prev) => prev.map((m) => (m.id === run.asstId ? { ...m, steers: [...(m.steers ?? []), { key: steer.key, text, status: "pending" }] } : m)));
    let res: ChatSteerResult;
    try {
      res = await steerAskZeno(runSessionRef.current ?? MAIN_SESSION_ID, text);
    } catch (err) {
      resolveSteer(run, steer, "queue", undefined, T().steerFailedQueued(errMsg(err, T().steerFailed)));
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
      // Still streaming here means the reply is wrapping up: the queue sends it right after.
      if (run.finished) sendFresh(); else resolveSteer(run, steer, "queue");
      return;
    }
    if (res.code === "unsupported" && !run.finished) {
      if (replyNeedsOwner(run.asstId)) { resolveSteer(run, steer, "queue", undefined, T().steerNeedsOwner); return; }
      onToast(T().steerUnsupported);
      sendFresh();
      return;
    }
    resolveSteer(run, steer, "queue", undefined, res.error || T().steerQueued);
  }, [onToast, patchSteer, replyNeedsOwner, resolveSteer]);

  /**
   * Picks up a run this tab did not start (another tab / a refresh, the Feishu bot, the queue dispatcher): draws the
   * owner's bubble from `/api/chat/active`, then replays + streams the reply via `/api/chat/attach`. Stop and steer work as usual.
   */
  const attachActive = useCallback(async (active: ChatActiveRun) => {
    if (abortRef.current || !mountedRef.current) return;
    const ctrl = new AbortController();
    abortRef.current = ctrl;
    const session = active.session_id || MAIN_SESSION_ID;
    runSessionRef.current = session;
    const seq = msgSeqRef.current++, at = active.started_at || new Date().toISOString(), asstId = `asst-${seq}`, userId = `user-${seq}`;
    setMessages((prev) => [
      ...prev.map((m) => (m.busySessionId ? { ...m, busySessionId: undefined } : m)),
      { id: userId, role: "user", content: active.user?.text ?? "", at, attachments: toAskAttachments(session, active.user?.attachments), status: "done", origin: active.origin },
      { id: asstId, role: "assistant", content: "", at, toolCalls: [], status: "running" },
    ]);
    setStreaming(true);
    const run = newRun(ctrl, asstId, userId, session, true);
    runSteersRef.current = run.steers;
    liveIdsRef.current.add(userId); liveIdsRef.current.add(asstId);
    const patchAsst = (fn: (cur: AskMessage) => AskMessage) => setMessages((prev) => prev.map((m) => (m.id === asstId ? fn(m) : m)));
    const dropBubbles = () => setMessages((prev) => prev.filter((m) => m.id !== userId && m.id !== asstId));
    // A dispatched queue item has left the queue by now.
    void refreshQueue();
    try {
      await pumpRun(run, (onEvent) => attachAskZeno(session, 0, onEvent, ctrl.signal), () => {});
      if (run.noActiveRun) dropBubbles(); // ended between /active and /attach: the reload shows the stored turn
      else if (!run.completed) patchAsst((cur) => finalizeTurn(cur, { status: "error", errorText: T().reattachLost }, "interrupted"));
    } catch (err) {
      if (isAbort(err)) {
        run.outcome = "aborted";
        patchAsst(abortedTurn);
      } else if (isMissingRoute(err)) {
        activeSupportedRef.current = false;
        dropBubbles();
      } else {
        patchAsst((cur) => finalizeTurn(cur, { status: "error", errorText: errMsg(err, T().reattachFailed) }, "error"));
      }
    } finally {
      finishRun(run);
    }
  }, [finishRun, pumpRun, refreshQueue]);
  attachActiveRef.current = attachActive;

  /** Attaches to the main session's running turn, if any (no-op while this tab already streams one). */
  const checkActiveRun = useCallback(async () => {
    if (abortRef.current || checkingActiveRef.current || !activeSupportedRef.current) return;
    checkingActiveRef.current = true;
    try {
      const run = await getActiveRun();
      if (run && !abortRef.current && mountedRef.current) void attachActiveRef.current(run);
    } finally {
      checkingActiveRef.current = false;
    }
  }, [getActiveRun]);
  checkActiveRef.current = checkActiveRun;

  const stopBackgroundRun = useCallback(async (messageId: string, runSessionId: string) => {
    const note = (await cancelAskZeno(runSessionId)) ? T().stoppedPrev : T().prevEnded;
    setMessages((prev) => prev.map((m) => (m.id === messageId ? { ...m, busySessionId: undefined, errorText: note } : m)));
  }, []);

  /** Loads the stored main session (keeping a live run's bubbles), refetches the queue and — unless `attach: false` — attaches to a running turn. */
  const loadMainSession = useCallback(async (opts?: { attach?: boolean }): Promise<ChatEnginePref | null> => {
    const reqId = ++selectReqRef.current;
    try {
      const { session: s } = await fetchMainChatSession();
      if (reqId !== selectReqRef.current) return null;
      setSessionId(s.id); setRollingSummary(s.rolling_summary ?? undefined); setArchivedCount(s.archived_count ?? 0);
      let pref: ChatEnginePref | null = null;
      if (enginesRef.current) { pref = normalizeEnginePref(s.engine_pref, enginesRef.current) ?? initialEnginePref(enginesRef.current); setEnginePref(pref); }
      const live = liveIdsRef.current;
      setMessages((prev) => [...recordsToMessages(s), ...prev.filter((m) => live.has(m.id))]);
      void refreshQueue();
      if (opts?.attach !== false) void checkActiveRun();
      return pref;
    } catch (err) {
      if (reqId === selectReqRef.current) onToast(errMsg(err, T().loadSessionFailed));
      return null;
    }
  }, [checkActiveRun, onToast, refreshQueue]);
  loadMainRef.current = loadMainSession;

  // Back on the tab: refetch the queue, and if a run is going on that this tab is not streaming, reload + attach to it.
  useEffect(() => {
    const onVisible = () => {
      if (document.visibilityState !== "visible" || sessionIdRef.current !== MAIN_SESSION_ID || !mountedRef.current) return;
      const now = Date.now();
      if (now - lastFocusCheckRef.current < 1500) return; // focus + visibilitychange fire together
      lastFocusCheckRef.current = now;
      void refreshQueue();
      if (abortRef.current || !activeSupportedRef.current) return;
      void (async () => {
        const run = await getActiveRun();
        if (run && !abortRef.current && mountedRef.current) void loadMainRef.current();
      })();
    };
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", onVisible);
    return () => { document.removeEventListener("visibilitychange", onVisible); window.removeEventListener("focus", onVisible); };
  }, [getActiveRun, refreshQueue]);

  const clearBoundTodo = useCallback(() => { setTodoId(undefined); setTodoTitle(undefined); setTodoDomain(undefined); }, []);
  const ensureDefaultSession = useCallback(() => { if (!blankStateRef.current) return; abortRef.current?.abort(); clearBoundTodo(); void loadMainSession(); }, [clearBoundTodo, loadMainSession]);

  const launch = useCallback((target: AskZenoTarget) => {
    const key = `${target.domain}|${target.todoId ?? ""}|${target.nonce ?? 0}`;
    if (target.nonce && key === lastLaunchKeyRef.current) return;
    lastLaunchKeyRef.current = key;
    setTodoId(target.todoId); setTodoTitle(target.todoId ? target.title : undefined); setTodoDomain(target.todoId ? target.domain : undefined);
    void (async () => {
      // A prompt sent right away would interrupt a running turn anyway, so don't attach to it first.
      const restored = sessionId === MAIN_SESSION_ID ? null : await loadMainSession({ attach: !target.initialPrompt });
      if (target.initialPrompt) void sendMessage(target.initialPrompt, { domainOverride: target.domain, todoIdOverride: target.todoId, ...(restored ? { enginePrefOverride: restored } : {}) });
    })();
  }, [sessionId, loadMainSession, sendMessage]);

  /**
   * Heavy-task handoff: cancels the running reply and turns it into a task session card. A run in the cross-domain view needs a
   * concrete domain first (`need_domain` → the caller shows a picker). The card renders inline right away; the session
   * reloads once the run has stopped so the stored "已转交" note shows.
   */
  const handoffToSession = useCallback(async (messageId: string, domain?: DomainId): Promise<HandoffResult> => {
    const m = messagesRef.current.find((x) => x.id === messageId);
    const dom = domain ?? (m?.runDomain && m.runDomain !== "all" ? m.runDomain : undefined);
    if (!dom) return "need_domain";
    try {
      const res = await handoffChatToSession(runSessionRef.current ?? sessionIdRef.current ?? MAIN_SESSION_ID, dom);
      if (!res.ok) {
        if (res.code === "need_domain") return "need_domain";
        onToast(res.error || T().handoffFailed);
        return "failed";
      }
      const proposal = res.proposal;
      setMessages((prev) => prev.map((x) => (x.id !== messageId ? x : {
        ...x, proposals: proposal ? upsertById(x.proposals, [proposal]) : x.proposals, heavy: x.heavy ? { ...x.heavy, handedOff: true } : x.heavy,
      })));
      onToast(T().handoffDone);
      if (abortRef.current) reloadAfterRunRef.current = true; else void loadMainRef.current({ attach: false });
      return "ok";
    } catch (err) {
      onToast(errMsg(err, T().handoffFailed));
      return "failed";
    }
  }, [onToast]);
  const dismissHeavy = useCallback((messageId: string) => {
    setMessages((prev) => prev.map((m) => (m.id === messageId && m.heavy ? { ...m, heavy: { ...m.heavy, dismissed: true } } : m)));
  }, []);

  const decidePermission = useCallback(async (requestId: string, decision: ChatPermissionDecision) => {
    const setStatus = (status: AskPermission["status"]) =>
      setMessages((prev) => prev.map((m) => m.permissions?.some((p) => p.request_id === requestId)
        ? { ...m, permissions: m.permissions.map((p) => (p.request_id === requestId ? { ...p, status } : p)) } : m));
    setStatus("deciding");
    try { await decideChatPermission({ session_id: sessionId ?? MAIN_SESSION_ID, request_id: requestId, decision }); }
    catch (err) { setStatus("expired"); onToast(errMsg(err, T().approvalFailed)); }
  }, [sessionId, onToast]);

  const updateProposal = useCallback((next: ActionProposal) => setMessages((p) => replaceMessageItem(p, "proposals", next)), []);
  const updateTaskGroup = useCallback((next: TaskGroupView) => setMessages((p) => p.map((m) => (
    m.taskGroups?.some((g) => groupKey(g) === groupKey(next)) ? { ...m, taskGroups: m.taskGroups.map((g) => (groupKey(g) === groupKey(next) ? next : g)) } : m
  ))), []);
  const updateDraft = useCallback((next: Draft) => {
    setMessages((p) => replaceMessageItem(p, "drafts", next));
  }, []);

  return {
    activeDomain, sessionId, todoId, todoTitle, rollingSummary, archivedCount, messages, updateDraft,
    ensureDefaultSession, input, setInput, attachments, addFiles, removeAttachment, takeAttachments, streaming, sendMessage, stopStreaming, stopBackgroundRun,
    queue, queueSupported, queueAction, queueMessage, removeQueued, editQueued, resumeQueue, steerMessage, steerMode, setSteerMode,
    handoffToSession, dismissHeavy,
    clearBoundTodo, updateProposal, updateTaskGroup, decidePermission, launch, engines, enginePref, chooseEnginePref,
    refreshEngines, chatPermissionMode: engines?.chat_permission_mode ?? "review", savingPermissionMode, setChatPermissionMode,
  };
}

export type AskZenoController = ReturnType<typeof useAskZeno>;
