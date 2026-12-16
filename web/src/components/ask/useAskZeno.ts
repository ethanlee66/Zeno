import { useCallback, useEffect, useRef, useState } from "react";
import {
  attachAskZeno, cancelAskZeno, decideChatPermission, deleteChatSession, enqueueChatMessage, fetchActiveChatRun,
  fetchChatEngines, fetchChatQueue, fetchChatSession, fetchChatSessions, fetchMainChatSession, handoffChatToSession,
  isMissingRoute, removeChatQueueItem, resumeChatQueue, steerAskZeno, streamAskZeno, updateChatPermissionMode,
  uploadChatAttachment,
} from "../../api";
import { brainConfigChanged } from "../../configBus";
import { tr } from "../../i18n";
import type {
  ActionProposal, ChatActiveRun, ChatAttachmentMeta, ChatEngineOption, ChatEnginePref, ChatEngines, ChatPermissionDecision,
  ChatPermissionMode, ChatPermissionRequestEvent, ChatPermissionStatus, ChatQueue, ChatRecord, ChatRunOrigin, ChatSession,
  ChatSessionSummary, ChatSteerResult, ChatSteerStatus, ChatStreamFrame, ChatToolRecord, ChatTriageRef, DomainId, DomainScope,
  Draft, SpawnItem, TaskGroupView, TokenUsage,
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
export interface AskMessage {
  /** `subagent_report`: the user side of a sub-agent follow-up turn (content = the server's digest), never an owner bubble. */
  id: string; role: "user" | "assistant" | "system_event" | "subagent_report"; content: string; at: string;
  attachments?: AskAttachment[]; engine?: string; model?: string; chatPermissionMode?: ChatPermissionMode;
  toolCalls?: ChatToolRecord[]; proposals?: ActionProposal[]; drafts?: Draft[]; permissions?: AskPermission[];
  /** Task groups drafted in this reply (whole-group approval). */
  taskGroups?: TaskGroupView[];
  durationSeconds?: number; usage?: TokenUsage; status: "running" | "done" | "error"; errorText?: string;
  busySessionId?: string; channel?: string; eventKind?: string; eventDomain?: string; eventRef?: string; triage?: ChatTriageRef;
  steers?: AskSteer[];
  /** Who started a reattached run (user bubble hint); `runDomain`: the run's domain from `run_started` / `meta`. */
  origin?: ChatRunOrigin; runDomain?: DomainScope;
  /** The running reply was handed to a task session (hides the handoff control). */
  handedOff?: boolean;
  /** Run of a reply that started sub-agents (or the batch a `subagent_report` covers) and those sub-agents. */
  runId?: string; spawns?: SpawnItem[];
}
export interface UseAskZenoOptions { onToast: ToastFn; }
/** How a `sendMessage` call ended. */
export interface SendOptions {
  sessionIdOverride?: string;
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
const SESSION_POLL_MS = 2500;
const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

function generateSessionId(): string {
  const bytes = new Uint8Array(6);
  if (typeof crypto !== "undefined" && typeof crypto.getRandomValues === "function") crypto.getRandomValues(bytes);
  else for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256);
  return `s_${Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")}`;
}

const sessionLabel = (s: Pick<ChatSessionSummary, "id" | "is_main" | "title">): string =>
  s.is_main || s.id === MAIN_SESSION_ID ? tr().ask.sessions.main : (s.title?.trim() || tr().ask.sessions.untitled);

const toBubbleAttachment = (sid: string, a: ReadyAttachment): AskAttachment =>
  ({ id: a.meta.id, name: a.meta.name || a.name, url: attachmentUrl(sid, a.meta.id), kind: a.meta.kind, size: a.meta.size });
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
/** Adds sub-agents not seen yet (a `spawn` frame, then the same ones again on `done`), keeping any known state. */
const mergeSpawns = (existing: SpawnItem[] | undefined, incoming: SpawnItem[] | undefined): SpawnItem[] | undefined => {
  if (!incoming?.length) return existing;
  const list = [...(existing ?? [])];
  for (const item of incoming) {
    const idx = list.findIndex((x) => x.proposal_id === item.proposal_id);
    if (idx === -1) list.push(item); else list[idx] = { ...list[idx], ...item, state: item.state ?? list[idx].state };
  }
  return list;
};
/** The pending user-side bubble of a run, from `/api/chat/active` or `run_started`: a follow-up run shows its batch report instead. */
const runUserPatch = (user: ChatActiveRun["user"] | undefined): Partial<AskMessage> =>
  user?.role === "subagent_report"
    ? { role: "subagent_report", content: user.text ?? "", runId: user.run_id, spawns: user.spawns?.length ? user.spawns : undefined, attachments: undefined }
    : {};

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
  runId: m.run_id, spawns: m.spawns?.length ? m.spawns : undefined,
  // Stored content already ends with the "⚠️ 本轮未完成" line, so no separate errorText.
  status: m.error ? "error" : "done",
});

/** Steer records sit between a turn's user and assistant records; they fold into that reply as inline markers.
 *  `subagent_report` records always stay standalone (the follow-up turn's own bubble). */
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
 * frame seen (re-attach resumes after it); `attached`: the run was picked up via `/api/chat/attach`, not started here;
 * `detached`: the user switched to another session while this run continues on the backend. `runId`: from `run_started`
 * (or `/api/chat/active` for an attach).
 */
interface RunState {
  ctrl: AbortController; asstId: string; userId: string; session: string; attached: boolean; detached: boolean; lastSeq: number; runId?: string;
  accepted: boolean; completed: boolean; noActiveRun: boolean; busy: boolean; outcome: SendOutcome; steers: RunSteers;
}
const newRun = (ctrl: AbortController, asstId: string, userId: string, session: string, attached: boolean): RunState => ({
  ctrl, asstId, userId, session, attached, detached: false, lastSeq: 0, accepted: false, completed: false, noActiveRun: false, busy: false, outcome: "failed",
  steers: { asstId, list: [], early: new Map(), finished: false },
});

/** A queued item's stored attachment, back as a ready composer item (for 编辑). */
const queuedToComposer = (sid: string, meta: ChatAttachmentMeta, key: string): ReadyAttachment => {
  const kind = meta.kind === "file" ? "file" : "image";
  return {
    key, name: meta.name, kind, size: meta.size, status: "ready",
    previewUrl: kind === "image" ? attachmentUrl(sid, meta.id) : undefined, meta: { ...meta, kind },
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
  const [sessions, setSessions] = useState<ChatSessionSummary[]>([]);
  const [maxConcurrent, setMaxConcurrent] = useState(4);
  const [unreadIds, setUnreadIds] = useState<Set<string>>(() => new Set());
  const [isNewDraft, setIsNewDraft] = useState(false);
  const [sessionDomain, setSessionDomain] = useState<DomainScope>("all");
  const [todoId, setTodoId] = useState<string | undefined>();
  const [todoTitle, setTodoTitle] = useState<string | undefined>();
  const [todoDomain, setTodoDomain] = useState<DomainScope | undefined>();
  const [sessionId, setSessionId] = useState<string | undefined>();
  const [messages, setMessages] = useState<AskMessage[]>([]);
  const [rollingSummary, setRollingSummary] = useState<string | undefined>();
  const [archivedCount, setArchivedCount] = useState(0);
  const [input, setInput] = useState("");
  const [attachments, setAttachments] = useState<ComposerAttachment[]>([]);
  // Server-side queue of the active session (null until fetched / on an older backend); `queueAction`: item id or "resume" in flight.
  const [queue, setQueueState] = useState<ChatQueue | null>(null);
  const [queueSupported, setQueueSupported] = useState(true);
  const [queueAction, setQueueAction] = useState<string | null>(null);
  const [streaming, setStreaming] = useState(false);
  const [engines, setEngines] = useState<ChatEngines | null>(null);
  const [enginePref, setEnginePref] = useState<ChatEnginePref | null>(null);
  const [savingPermissionMode, setSavingPermissionMode] = useState(false);
  const [steerMode, setSteerModeState] = useState<SteerMode>(readSteerMode);

  const savingPermissionRef = useRef(false);
  const inputRef = useRef(input);
  inputRef.current = input;
  const attachmentsRef = useRef<ComposerAttachment[]>([]);
  attachmentsRef.current = attachments;
  const attachSeqRef = useRef(1);
  const uploadCtrlsRef = useRef(new Map<string, AbortController>());
  // Per-session composer drafts so switching between parallel chats never loses unsent text or ready attachments.
  const draftsRef = useRef(new Map<string, { text: string; attachments: ReadyAttachment[] }>());
  const queueRef = useRef<ChatQueue | null>(null);
  const queueReqRef = useRef(0);
  // false once the backend answered 404 for the queue / run-reattach routes (older build): those features stay off silently.
  const queueSupportedRef = useRef(true);
  const activeSupportedRef = useRef(true);
  const pollingRef = useRef(false);
  // Session whose `/api/chat/active` check is in flight (a check for another session does not block this one).
  const checkingActiveRef = useRef<string | null>(null);
  // Runs the owner stopped from this tab: `/api/chat/active` keeps listing them until their log closes, never re-attach.
  const cancelledRunIdsRef = useRef(new Set<string>());
  const lastFocusCheckRef = useRef(0);
  // Bubble ids of the run being streamed right now: a session reload keeps them instead of wiping the live reply.
  const liveIdsRef = useRef(new Set<string>());
  const reloadAfterRunRef = useRef(false);
  const sessionIdRef = useRef<string | undefined>(sessionId);
  sessionIdRef.current = sessionId;
  const isNewDraftRef = useRef(isNewDraft);
  isNewDraftRef.current = isNewDraft;
  const sessionDomainRef = useRef<DomainScope>(sessionDomain);
  sessionDomainRef.current = sessionDomain;
  const mountedRef = useRef(true);
  // Local object URLs only back composer image previews until the upload lands (then the server URL takes over);
  // each is revoked when its item is discarded / swapped, and any still alive are revoked on unmount.
  const ownedUrlsRef = useRef(new Set<string>());
  const makeUrl = (blob: Blob) => { const url = URL.createObjectURL(blob); ownedUrlsRef.current.add(url); return url; };
  const revokeUrl = (url: string | undefined) => { if (url && ownedUrlsRef.current.delete(url)) URL.revokeObjectURL(url); };
  const enginesRef = useRef<ChatEngines | null>(null);
  const msgSeqRef = useRef(1);
  const selectReqRef = useRef(0);
  const activeRunRef = useRef<RunState | null>(null);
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
  // Tracks last observed background run states to toast on completion / pending tool approval.
  const prevRunsRef = useRef(new Map<string, { running: boolean; pendingPermission: boolean; title: string }>());
  const sessionsReqRef = useRef(0);
  // Cross-calls between the run plumbing below (attach ↔ reload ↔ active check) go through refs to the latest closures.
  const attachActiveRef = useRef<(run: ChatActiveRun) => Promise<void>>(async () => {});
  const loadSessionRef = useRef<(id: string, opts?: { attach?: boolean }) => Promise<ChatEnginePref | null>>(async () => null);
  const checkActiveRef = useRef<(sid?: string) => Promise<void>>(async () => {});

  const currentSessionId = sessionId ?? MAIN_SESSION_ID;
  const activeDomain: DomainScope = todoId && todoDomain ? todoDomain : sessionDomain;
  const canUnbindTodo = Boolean(todoId && (currentSessionId === MAIN_SESSION_ID || isNewDraft || sessionDomain === "all" || messages.length === 0));

  const refreshEngines = useCallback(async () => {
    try {
      const res = await fetchChatEngines();
      const next: ChatEngines = { default: res.default ?? null, options: res.options ?? [], chat_permission_mode: res.chat_permission_mode === "full_access" ? "full_access" : "review" };
      enginesRef.current = next;
      setEngines(next);
      setEnginePref((prev) => normalizeEnginePref(prev, next) ?? initialEnginePref(next));
    } catch { /* non-fatal */ }
  }, []);

  /** Refetches all sessions with live running / pending_permission / queue status, notifying when a background chat finishes or needs approval. */
  const refreshSessions = useCallback(async (): Promise<ChatSessionSummary[] | null> => {
    const req = ++sessionsReqRef.current;
    try {
      const res = await fetchChatSessions();
      if (req !== sessionsReqRef.current || !mountedRef.current) return null;
      const list = Array.isArray(res.sessions) ? res.sessions : [];
      if (typeof res.max_concurrent === "number" && res.max_concurrent > 0) setMaxConcurrent(res.max_concurrent);
      const curSid = sessionIdRef.current ?? MAIN_SESSION_ID;
      const prev = prevRunsRef.current;
      const finishedIds: string[] = [];
      // A run of the open session this tab did not start (a sub-agent follow-up, the queue, another tab) just began: attach.
      const cur = list.find((s) => s.id === curSid);
      if (cur?.running && !prev.get(curSid)?.running && !abortRef.current && !isNewDraftRef.current && !pendingCancelRef.current) {
        void checkActiveRef.current(curSid);
      }
      for (const s of list) {
        const before = prev.get(s.id);
        const label = sessionLabel(s);
        if (before?.running && !s.running && s.id !== curSid) {
          finishedIds.push(s.id);
          onToast(T().bgSessionDone(label));
        } else if (!before?.pendingPermission && s.pending_permission && s.id !== curSid) {
          onToast(T().bgSessionPermission(label));
        }
      }
      if (finishedIds.length) {
        setUnreadIds((cur) => {
          const next = new Set(cur);
          for (const id of finishedIds) next.add(id);
          return next;
        });
      }
      const nextMap = new Map<string, { running: boolean; pendingPermission: boolean; title: string }>();
      for (const s of list) nextMap.set(s.id, { running: Boolean(s.running), pendingPermission: Boolean(s.pending_permission), title: sessionLabel(s) });
      prevRunsRef.current = nextMap;
      setSessions(list);
      return list;
    } catch {
      return null;
    }
  }, [onToast]);

  useEffect(() => { void refreshEngines(); }, [refreshEngines]);
  useEffect(() => brainConfigChanged.on(() => { void refreshEngines(); }), [refreshEngines]);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (activeRunRef.current) activeRunRef.current.detached = true;
      abortRef.current?.abort();
    };
  }, []);
  useEffect(() => () => { for (const c of uploadCtrlsRef.current.values()) c.abort(); uploadCtrlsRef.current.clear(); }, []);
  useEffect(() => () => { for (const url of ownedUrlsRef.current) URL.revokeObjectURL(url); ownedUrlsRef.current.clear(); }, []);

  // Poll session list while any chat is running so background completions & tool-approval requests surface promptly.
  const anySessionRunning = streaming || sessions.some((s) => s.running);
  useEffect(() => {
    if (!anySessionRunning) return;
    const id = window.setInterval(() => {
      if (document.visibilityState === "visible" && mountedRef.current) void refreshSessions();
    }, SESSION_POLL_MS);
    return () => window.clearInterval(id);
  }, [anySessionRunning, refreshSessions]);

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

  /** Downscales (images only) and uploads one composer item into `targetSid`; on failure the item is dropped with the server's message. */
  const uploadOne = useCallback(async (key: string, file: File, prepare: boolean, targetSid: string) => {
    const ctrl = new AbortController();
    uploadCtrlsRef.current.set(key, ctrl);
    const alive = () => !ctrl.signal.aborted && sessionIdRef.current === targetSid && attachmentsRef.current.some((a) => a.key === key);
    let name = file.name || tr().ask.attach.file;
    try {
      let blob: Blob = file;
      if (prepare) {
        const img = await prepareChatImage(file);
        if (!alive()) return;
        blob = img.blob; name = img.name;
        updateAttachments((list) => list.map((a) => (a.key === key ? { ...a, name, size: img.size, status: "uploading" } : a)));
      }
      const meta = await uploadChatAttachment(targetSid, name, blob, ctrl.signal);
      if (!alive()) return;
      const localUrl = attachmentsRef.current.find((a) => a.key === key)?.previewUrl;
      const previewUrl = meta.kind === "image" ? attachmentUrl(targetSid, meta.id) : undefined;
      updateAttachments((list) => list.map((a) => (a.key === key ? { ...a, name: meta.name || name, size: meta.size, kind: meta.kind, status: "ready", meta, previewUrl } : a)));
      // Let the thumbnail switch to the server copy before dropping the local preview.
      if (localUrl) setTimeout(() => revokeUrl(localUrl), 2000);
    } catch (err) {
      if (ctrl.signal.aborted || sessionIdRef.current !== targetSid || !attachmentsRef.current.some((a) => a.key === key)) return;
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
    const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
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
        status: prepare ? "processing" : "uploading", previewUrl: kind === "image" ? makeUrl(file) : undefined, sourceFile: file,
      };
      return { item, file, prepare };
    });
    if (!batch.length) return;
    updateAttachments((list) => [...list, ...batch.map((b) => b.item)]);
    for (const { item, file, prepare } of batch) void uploadOne(item.key, file, prepare, targetSid);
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
  const refreshQueue = useCallback(async (sid?: string): Promise<ChatQueue | null> => {
    if (!queueSupportedRef.current) return null;
    const targetSid = sid ?? sessionIdRef.current ?? MAIN_SESSION_ID;
    const req = ++queueReqRef.current;
    try {
      const { queue: q } = await fetchChatQueue(targetSid);
      const next = normalizeQueue(q);
      // A newer fetch / mutation or a session switch already landed: keep its answer.
      if (req === queueReqRef.current && (sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) {
        queueRef.current = next; setQueueState(next);
      }
      return next;
    } catch (err) {
      if (isMissingRoute(err)) markQueueUnsupported();
      return null;
    }
  }, [markQueueUnsupported]);
  /** The target session's running turn (any origin), or null; an older backend (404) turns reattach off for good. */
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
  }, []);

  /**
   * After a run ends with items still queued (and not paused), the server dispatcher starts the next one: poll
   * `/api/chat/active` (1s, up to ~10s) and attach to it as soon as it appears.
   */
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
        // The dispatcher may take the item out just before its run shows up: give it one more look.
        if (!q.items.length && ++emptySeen >= 2) return;
      }
    } finally {
      pollingRef.current = false;
    }
  }, [getActiveRun, refreshQueue]);
  const afterRunEnded = useCallback(async (targetSid: string) => {
    // With sub-agents already finished, the server starts their follow-up turn right after this one: look for it once.
    if (messagesRef.current.some((m) => m.role === "assistant" && m.spawns?.length)) {
      void sleep(1500).then(() => {
        if (mountedRef.current && !pendingCancelRef.current && (sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) void checkActiveRef.current(targetSid);
      });
    }
    const q = await refreshQueue(targetSid);
    if (q && q.items.length && !q.paused) void pollForDispatch(targetSid);
  }, [refreshQueue, pollForDispatch]);

  /**
   * Adds a message to the server queue (sent in order after the running reply). On refusal the text and attachments go
   * back into the composer; an older backend without the queue answers with a toast.
   */
  const queueMessage = useCallback(async (text: string, items: ReadyAttachment[]): Promise<boolean> => {
    const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
    const giveBack = () => returnToComposer(text, items);
    if (!queueSupportedRef.current) { onToast(T().queueUnsupported); giveBack(); return false; }
    try {
      const { queue: q } = await enqueueChatMessage({
        session_id: targetSid, text, domain: activeDomain,
        ...(items.length ? { attachment_ids: items.map((a) => a.meta.id) } : {}), ...(todoId ? { todo_id: todoId } : {}),
      });
      if ((sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) applyQueue(q);
      void refreshSessions();
      return true;
    } catch (err) {
      if (isMissingRoute(err)) { markQueueUnsupported(); onToast(T().queueUnsupported); }
      else onToast(errMsg(err, T().queueFailed));
      giveBack();
      return false;
    }
  }, [activeDomain, todoId, applyQueue, markQueueUnsupported, onToast, refreshSessions, returnToComposer]);
  /** Removes one queued item; `edit` also puts its text / attachments back into the composer. */
  const removeQueued = useCallback(async (id: string, edit = false) => {
    const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
    const item = queueRef.current?.items.find((x) => x.id === id);
    if (!item) return;
    setQueueAction(id);
    try {
      const { queue: q } = await removeChatQueueItem(targetSid, id);
      if ((sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) {
        applyQueue(q);
        if (edit) returnToComposer(item.text, (item.attachments ?? []).map((a) => queuedToComposer(targetSid, a, `att-${attachSeqRef.current++}`)));
      }
      void refreshSessions();
    } catch (err) {
      onToast(errMsg(err, edit ? T().editQueuedFailed : T().deleteQueuedFailed));
      void refreshQueue(targetSid);
    } finally {
      setQueueAction((cur) => (cur === id ? null : cur));
    }
  }, [applyQueue, onToast, refreshQueue, refreshSessions, returnToComposer]);
  const editQueued = useCallback((id: string) => removeQueued(id, true), [removeQueued]);
  /** Clears a pause (or nudges an idle queue): the server dispatches the next item when nothing is running. */
  const resumeQueue = useCallback(async () => {
    const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
    setQueueAction("resume");
    try {
      const { queue: q } = await resumeChatQueue(targetSid);
      if ((sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) applyQueue(q);
      void pollForDispatch(targetSid);
      void refreshSessions();
    } catch (err) {
      onToast(errMsg(err, T().resumeFailed));
      void refreshQueue(targetSid);
    } finally {
      setQueueAction((cur) => (cur === "resume" ? null : cur));
    }
  }, [applyQueue, onToast, pollForDispatch, refreshQueue, refreshSessions]);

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

  /**
   * Detaches the frontend SSE reader when switching sessions without stopping the backend run.
   * Optimistically marks the detached session as running so the background poller tracks its completion.
   */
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
    for (const c of uploadCtrlsRef.current.values()) c.abort();
    uploadCtrlsRef.current.clear();
  }, []);

  /** Owner stop (works for a re-attached run too): cancels the run on the server — which pauses the queue — then drops the stream. */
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

  // ---- Shared SSE frame handling: a console send and a re-attached run feed the same handler ----
  const applyFrame = useCallback((run: RunState, ev: ChatStreamFrame, giveBack: () => void) => {
    if (run.detached) return;
    if (ev.seq !== undefined) {
      if (ev.seq <= run.lastSeq) return; // already applied before a re-attach
      run.lastSeq = ev.seq;
    }
    const patchAsst = (fn: (cur: AskMessage) => AskMessage) => setMessages((prev) => prev.map((m) => (m.id === run.asstId ? fn(m) : m)));
    const steers = run.steers;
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
        const { proposal_id, domain, title, run_id } = ev.data;
        patchAsst((cur) => ({ ...cur, runId: run_id || cur.runId, spawns: mergeSpawns(cur.spawns, [{ proposal_id, domain, title }]) }));
        break;
      }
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
          runId: ev.data.run_id ?? cur.runId, spawns: mergeSpawns(cur.spawns, ev.data.spawns),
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
        patchAsst((cur) => finalizeTurn(cur, {
          status: "error", errorText, busySessionId: busy ? run.session : undefined, runId: ev.data.run_id ?? cur.runId, spawns: mergeSpawns(cur.spawns, ev.data.spawns),
        }, "interrupted"));
        giveBack();
        onToast(errorText);
        break;
      }
    }
  }, [applySteerEvent, onToast, refreshSessions]);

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
    liveIdsRef.current.delete(run.userId); liveIdsRef.current.delete(run.asstId);
    if (run.detached) {
      if (mountedRef.current) void refreshSessions();
      return;
    }
    // A superseded run (a newer send already took over) must not flip the shared streaming flag off.
    const current = abortRef.current === run.ctrl;
    if (current) { activeRunRef.current = null; abortRef.current = null; runSessionRef.current = undefined; setStreaming(false); }
    // Accepted steers the server never settled (stop / error / lost stream) go back to the composer.
    run.steers.finished = true;
    for (const st of run.steers.list) if (st.state === "pending") resolveSteer(run.steers, st, "dropped");
    if (!current || !mountedRef.current) return;
    // The turn ended out of sight (lost stream), a re-attached run finished, or it was handed to a task session: show the stored turn.
    const reload = run.noActiveRun || reloadAfterRunRef.current || (run.attached && run.completed);
    reloadAfterRunRef.current = false;
    if (reload) void loadSessionRef.current(run.session, { attach: false });
    if (run.busy) void checkActiveRef.current(run.session);
    void afterRunEnded(run.session);
    void refreshSessions();
  }, [afterRunEnded, refreshSessions, resolveSteer]);

  const sendMessage = useCallback(async (rawText: string, opts?: SendOptions): Promise<SendOutcome> => {
    const text = rawText.trim(), items = opts?.attachments ?? [];
    // Attachment-only turns send empty text; the backend gives the engine a neutral "look at the attachment" instruction.
    if (!text && !items.length) return "skipped";
    if (pendingCancelRef.current) await pendingCancelRef.current;
    const targetSid = opts?.sessionIdOverride ?? sessionIdRef.current ?? MAIN_SESSION_ID;
    const targetDomain = opts?.domainOverride ?? activeDomain;
    const targetTodoId = opts && "todoIdOverride" in opts ? opts.todoIdOverride : todoId;

    // Interrupt-and-restart on the SAME session: `replace` keeps the server queue running.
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
    // Uploads already live on the server, so the optimistic bubble can point at the stored copies directly.
    const localAttachments: AskAttachment[] | undefined = items.length ? items.map((a) => toBubbleAttachment(targetSid, a)) : undefined;
    setMessages((prev) => [
      ...prev.map((m) => (m.busySessionId ? { ...m, busySessionId: undefined } : m)),
      { id: userId, role: "user", content: text, at: nowIso, attachments: localAttachments, status: "done" },
      { id: asstId, role: "assistant", content: "", at: nowIso, toolCalls: [], status: "running" },
    ]);
    setStreaming(true);

    const patchAsst = (fn: (cur: AskMessage) => AskMessage) => setMessages((prev) => prev.map((m) => (m.id === asstId ? fn(m) : m)));
    const run = newRun(ctrl, asstId, userId, targetSid, false);
    activeRunRef.current = run;
    runSteersRef.current = run.steers;
    liveIdsRef.current.add(userId); liveIdsRef.current.add(asstId);
    // `meta` is only emitted once the backend has validated and stored the turn; any failure before it means the
    // owner's input never landed, so give the attachments (and text) back instead of losing them.
    const giveBack = () => {
      if (run.accepted || run.detached) return;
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
          ...((opts && "enginePrefOverride" in opts ? opts.enginePrefOverride : enginePref) ?? {}),
        },
        onEvent,
        ctrl.signal,
      ), giveBack);

      if (run.detached) return "done";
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
      if (run.detached) return "done";
      if (isAbort(err)) {
        run.outcome = "aborted";
        patchAsst(abortedTurn);
      } else {
        const busy = (err as { data?: { code?: string } } | null)?.data?.code === "session_busy";
        if (busy) run.busy = true;
        const msg = busy ? T().sessionBusy : errMsg(err, T().askFailed);
        patchAsst((cur) => finalizeTurn(cur, { status: "error", errorText: msg, busySessionId: busy ? targetSid : undefined }, "error"));
        giveBack();
        onToast(msg);
      }
    } finally {
      finishRun(run);
    }
    return run.outcome;
  }, [activeDomain, todoId, enginePref, onToast, restoreAttachments, returnToComposer, pumpRun, finishRun]);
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
    const targetSid = runSessionRef.current ?? sessionIdRef.current ?? MAIN_SESSION_ID;
    const steer: RunSteer = { key: `steer-${steerSeqRef.current++}`, text, state: "sending" };
    run.list.push(steer);
    setMessages((prev) => prev.map((m) => (m.id === run.asstId ? { ...m, steers: [...(m.steers ?? []), { key: steer.key, text, status: "pending" }] } : m)));
    let res: ChatSteerResult;
    try {
      res = await steerAskZeno(targetSid, text);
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
   * Picks up a run this tab did not start (another tab / a refresh, switching back from another parallel chat, the Feishu bot,
   * or the queue dispatcher): draws the owner's bubble from `/api/chat/active`, then replays + streams the reply via `/api/chat/attach`.
   */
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
    // A dispatched queue item has left the queue by now.
    void refreshQueue(session);
    try {
      await pumpRun(run, (onEvent) => attachAskZeno(session, 0, onEvent, ctrl.signal), () => {});
      if (run.detached) return;
      if (run.noActiveRun) dropBubbles(); // ended between /active and /attach: the reload shows the stored turn
      else if (!run.completed) patchAsst((cur) => finalizeTurn(cur, { status: "error", errorText: T().reattachLost }, "interrupted"));
    } catch (err) {
      if (run.detached) return;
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

  /** Attaches to the active session's running turn, if any (no-op while this tab already streams one). */
  const checkActiveRun = useCallback(async (sid?: string) => {
    const targetSid = sid ?? sessionIdRef.current ?? MAIN_SESSION_ID;
    if (abortRef.current || checkingActiveRef.current === targetSid || !activeSupportedRef.current) return;
    checkingActiveRef.current = targetSid;
    try {
      const run = await getActiveRun(targetSid);
      if (run && !cancelledRunIdsRef.current.has(run.run_id) && !abortRef.current && mountedRef.current && (sessionIdRef.current ?? MAIN_SESSION_ID) === targetSid) {
        void attachActiveRef.current(run);
      }
    } finally {
      if (checkingActiveRef.current === targetSid) checkingActiveRef.current = null;
    }
  }, [getActiveRun]);
  checkActiveRef.current = checkActiveRun;

  /**
   * Called by a sub-agent group's status poll. Follow-up turns are started by the server, so look for one of the open
   * session (cheap `/api/chat/active`); `followupStarted` (a child was just reported) reloads instead, so a follow-up
   * that already ended while nothing streamed here shows up too.
   */
  const syncSubagents = useCallback((sid: string, followupStarted: boolean) => {
    if (!mountedRef.current || abortRef.current || pendingCancelRef.current || isNewDraftRef.current || (sessionIdRef.current ?? MAIN_SESSION_ID) !== sid) return;
    if (followupStarted) void loadSessionRef.current(sid); else void checkActiveRef.current(sid);
  }, []);

  const stopBackgroundRun = useCallback(async (messageId: string, runSessionId: string) => {
    const note = (await cancelAskZeno(runSessionId)) ? T().stoppedPrev : T().prevEnded;
    setMessages((prev) => prev.map((m) => (m.id === messageId ? { ...m, busySessionId: undefined, errorText: note } : m)));
    void refreshSessions();
  }, [refreshSessions]);

  /** Loads one stored session (keeping a live run's bubbles), refetches its queue and — unless `attach: false` — attaches to its running turn. */
  const loadSession = useCallback(async (id: string, opts?: { attach?: boolean }): Promise<ChatEnginePref | null> => {
    const reqId = ++selectReqRef.current;
    setSessionId(id); sessionIdRef.current = id;
    setIsNewDraft(false); isNewDraftRef.current = false;
    try {
      const { session: s } = id === MAIN_SESSION_ID ? await fetchMainChatSession() : await fetchChatSession(id);
      if (reqId !== selectReqRef.current || !mountedRef.current) return null;
      setSessionId(s.id); sessionIdRef.current = s.id;
      setSessionDomain(s.domain || "all"); sessionDomainRef.current = s.domain || "all";
      if (s.todo_id) {
        setTodoId(s.todo_id);
        setTodoDomain(s.domain !== "all" ? s.domain : undefined);
      } else if (id !== MAIN_SESSION_ID) {
        setTodoId(undefined); setTodoTitle(undefined); setTodoDomain(undefined);
      }
      setRollingSummary(s.rolling_summary ?? undefined); setArchivedCount(s.archived_count ?? 0);
      let pref: ChatEnginePref | null = null;
      if (enginesRef.current) { pref = normalizeEnginePref(s.engine_pref, enginesRef.current) ?? initialEnginePref(enginesRef.current); setEnginePref(pref); }
      const live = liveIdsRef.current;
      setMessages((prev) => [...recordsToMessages(s), ...prev.filter((m) => live.has(m.id))]);
      void refreshQueue(s.id);
      void refreshSessions();
      if (opts?.attach !== false) void checkActiveRun(s.id);
      return pref;
    } catch (err) {
      if (reqId === selectReqRef.current) onToast(errMsg(err, T().loadSessionFailed));
      return null;
    }
  }, [checkActiveRun, onToast, refreshQueue, refreshSessions]);
  loadSessionRef.current = loadSession;

  const saveDraftFor = useCallback((sid: string | undefined) => {
    if (!sid) return;
    const text = inputRef.current;
    const ready = attachmentsRef.current.filter(isReadyAttachment);
    if (text || ready.length) draftsRef.current.set(sid, { text, attachments: ready });
    else draftsRef.current.delete(sid);
  }, []);

  const restoreDraftFor = useCallback((sid: string) => {
    const saved = draftsRef.current.get(sid);
    setInput(saved?.text ?? "");
    updateAttachments(() => saved?.attachments ?? []);
  }, [updateAttachments]);

  const clearUnread = useCallback((id: string) => {
    setUnreadIds((cur) => {
      if (!cur.has(id)) return cur;
      const next = new Set(cur);
      next.delete(id);
      return next;
    });
  }, []);

  /** Switches to an existing session (`main` or a parallel chat) without stopping whatever was running in the previous one. */
  const selectSession = useCallback((id: string) => {
    clearUnread(id);
    if (id === sessionIdRef.current && !isNewDraftRef.current) return;
    saveDraftFor(sessionIdRef.current);
    detachCurrentStream();
    setMessages([]);
    setQueueState(null); queueRef.current = null;
    setRollingSummary(undefined); setArchivedCount(0);
    setTodoId(undefined); setTodoTitle(undefined); setTodoDomain(undefined);
    setSessionDomain("all"); sessionDomainRef.current = "all";
    restoreDraftFor(id);
    void loadSession(id);
  }, [clearUnread, detachCurrentStream, loadSession, restoreDraftFor, saveDraftFor]);

  /** Opens a fresh parallel session so the owner can start another task immediately while earlier chats keep running. */
  const createNewSession = useCallback((opts?: { domain?: DomainScope; todoId?: string; todoTitle?: string }): string => {
    if (!(isNewDraftRef.current && !inputRef.current && !attachmentsRef.current.length)) {
      saveDraftFor(sessionIdRef.current);
    }
    detachCurrentStream();
    selectReqRef.current++;
    const nextId = generateSessionId();
    const dom = opts?.domain ?? "all";
    setSessionId(nextId); sessionIdRef.current = nextId;
    setIsNewDraft(true); isNewDraftRef.current = true;
    setSessionDomain(dom); sessionDomainRef.current = dom;
    setTodoId(opts?.todoId); setTodoTitle(opts?.todoId ? opts.todoTitle : undefined); setTodoDomain(opts?.todoId ? dom : undefined);
    setMessages([]);
    setQueueState(null); queueRef.current = null;
    setRollingSummary(undefined); setArchivedCount(0);
    setInput("");
    updateAttachments(() => []);
    return nextId;
  }, [detachCurrentStream, saveDraftFor, updateAttachments]);

  /**
   * Sends the current composer message in a brand-new parallel session while the busy session continues uninterrupted.
   * Re-uploads any ready attachments into the new session so per-session attachment isolation stays intact.
   */
  const sendInNewSession = useCallback(async (rawText: string, items: ReadyAttachment[] = []): Promise<SendOutcome> => {
    const text = rawText.trim();
    if (!text && !items.length) return "skipped";
    const fromSid = sessionIdRef.current ?? MAIN_SESSION_ID;
    // The caller already moved text/attachments out of the busy session's composer; don't leave a stale draft there.
    draftsRef.current.delete(fromSid);
    const newSid = createNewSession({ domain: "all" });
    let transferred: ReadyAttachment[] = [];
    if (items.length) {
      try {
        transferred = await Promise.all(items.map(async (item) => {
          let blob: Blob;
          if (item.sourceFile) {
            blob = item.kind === "image" && CHAT_IMAGE_MIMES.includes(item.sourceFile.type)
              ? (await prepareChatImage(item.sourceFile)).blob
              : item.sourceFile;
          } else {
            const resp = await fetch(attachmentUrl(fromSid, item.meta.id));
            if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
            blob = await resp.blob();
          }
          const meta = await uploadChatAttachment(newSid, item.meta.name || item.name, blob);
          const previewUrl = meta.kind === "image" ? attachmentUrl(newSid, meta.id) : undefined;
          return { ...item, key: `att-${attachSeqRef.current++}`, meta, previewUrl };
        }));
      } catch {
        if (text) setInput(text);
        onToast(T().newChatUploadFailed);
        return "failed";
      }
    }
    return sendMessageRef.current(text, { sessionIdOverride: newSid, domainOverride: "all", todoIdOverride: undefined, attachments: transferred, restoreText: true });
  }, [createNewSession, onToast]);

  /** Deletes a parallel session (cancelling any active run on the backend) and falls back to `main` if it was open. */
  const deleteSession = useCallback(async (id: string): Promise<boolean> => {
    if (id === MAIN_SESSION_ID) return false;
    if (isNewDraftRef.current && sessionIdRef.current === id) {
      draftsRef.current.delete(id);
      selectSession(MAIN_SESSION_ID);
      return true;
    }
    try {
      await deleteChatSession(id);
      draftsRef.current.delete(id);
      prevRunsRef.current.delete(id);
      clearUnread(id);
      setSessions((prev) => prev.filter((s) => s.id !== id));
      if (sessionIdRef.current === id) {
        detachCurrentStream();
        setMessages([]);
        setQueueState(null); queueRef.current = null;
        setRollingSummary(undefined); setArchivedCount(0);
        setTodoId(undefined); setTodoTitle(undefined); setTodoDomain(undefined);
        setSessionDomain("all"); sessionDomainRef.current = "all";
        restoreDraftFor(MAIN_SESSION_ID);
        void loadSession(MAIN_SESSION_ID);
      } else {
        void refreshSessions();
      }
      return true;
    } catch (err) {
      onToast(errMsg(err, T().deleteSessionFailed));
      return false;
    }
  }, [clearUnread, detachCurrentStream, loadSession, onToast, refreshSessions, restoreDraftFor, selectSession]);

  // Back on the tab: refetch sessions & queue, and if the active session has a run this tab is not streaming, reload + attach.
  useEffect(() => {
    const onVisible = () => {
      if (document.visibilityState !== "visible" || !sessionIdRef.current || !mountedRef.current) return;
      const now = Date.now();
      if (now - lastFocusCheckRef.current < 1500) return; // focus + visibilitychange fire together
      lastFocusCheckRef.current = now;
      void refreshSessions();
      if (isNewDraftRef.current) return;
      const curSid = sessionIdRef.current;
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
  }, [getActiveRun, refreshQueue, refreshSessions]);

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
    const curSid = sessionIdRef.current;
    const busyNow = Boolean(abortRef.current);
    const domainLocked = Boolean(curSid && curSid !== MAIN_SESSION_ID && !isNewDraftRef.current && sessionDomainRef.current !== target.domain && messagesRef.current.length > 0);
    // Never interrupt a running reply when launching from a todo / brief: spin up a parallel chat instead.
    if (busyNow || domainLocked) {
      const nextSid = createNewSession({ domain: target.domain, todoId: target.todoId, todoTitle: target.title });
      if (busyNow) onToast(T().launchedInNewChat);
      if (target.initialPrompt) {
        void sendMessageRef.current(target.initialPrompt, { sessionIdOverride: nextSid, domainOverride: target.domain, todoIdOverride: target.todoId });
      }
      return;
    }
    setTodoId(target.todoId); setTodoTitle(target.todoId ? target.title : undefined); setTodoDomain(target.todoId ? target.domain : undefined);
    void (async () => {
      const useSid = curSid ?? MAIN_SESSION_ID;
      const restored = curSid ? null : await loadSession(MAIN_SESSION_ID, { attach: !target.initialPrompt });
      if (target.initialPrompt) {
        void sendMessageRef.current(target.initialPrompt, {
          sessionIdOverride: useSid, domainOverride: target.domain, todoIdOverride: target.todoId,
          ...(restored ? { enginePrefOverride: restored } : {}),
        });
      }
    })();
  }, [createNewSession, loadSession, onToast]);

  /**
   * Task-session handoff: cancels the running reply and turns it into a task session card. A run in the cross-domain view needs a
   * concrete domain first (`need_domain` → the caller shows a picker). The card renders inline right away; the session
   * reloads once the run has stopped so the stored "已转交" note shows.
   */
  const handoffToSession = useCallback(async (messageId: string, domain?: DomainId): Promise<HandoffResult> => {
    const m = messagesRef.current.find((x) => x.id === messageId);
    const dom = domain ?? (m?.runDomain && m.runDomain !== "all" ? m.runDomain : undefined);
    if (!dom) return "need_domain";
    const targetSid = runSessionRef.current ?? sessionIdRef.current ?? MAIN_SESSION_ID;
    try {
      const res = await handoffChatToSession(targetSid, dom);
      if (!res.ok) {
        if (res.code === "need_domain") return "need_domain";
        onToast(res.error || T().handoffFailed);
        return "failed";
      }
      const proposal = res.proposal;
      setMessages((prev) => prev.map((x) => (x.id !== messageId ? x : {
        ...x, proposals: proposal ? upsertById(x.proposals, [proposal]) : x.proposals, handedOff: true,
      })));
      onToast(T().handoffDone);
      if (abortRef.current) reloadAfterRunRef.current = true; else void loadSessionRef.current(targetSid, { attach: false });
      return "ok";
    } catch (err) {
      onToast(errMsg(err, T().handoffFailed));
      return "failed";
    }
  }, [onToast]);

  const decidePermission = useCallback(async (requestId: string, decision: ChatPermissionDecision) => {
    const targetSid = sessionIdRef.current ?? MAIN_SESSION_ID;
    const setStatus = (status: AskPermission["status"]) =>
      setMessages((prev) => prev.map((m) => m.permissions?.some((p) => p.request_id === requestId)
        ? { ...m, permissions: m.permissions.map((p) => (p.request_id === requestId ? { ...p, status } : p)) } : m));
    setStatus("deciding");
    try {
      await decideChatPermission({ session_id: targetSid, request_id: requestId, decision });
      void refreshSessions();
    } catch (err) {
      setStatus("expired"); onToast(errMsg(err, T().approvalFailed));
    }
  }, [onToast, refreshSessions]);

  const updateProposal = useCallback((next: ActionProposal) => setMessages((p) => replaceMessageItem(p, "proposals", next)), []);
  const updateTaskGroup = useCallback((next: TaskGroupView) => setMessages((p) => p.map((m) => (
    m.taskGroups?.some((g) => groupKey(g) === groupKey(next)) ? { ...m, taskGroups: m.taskGroups.map((g) => (groupKey(g) === groupKey(next) ? next : g)) } : m
  ))), []);
  const updateDraft = useCallback((next: Draft) => {
    setMessages((p) => replaceMessageItem(p, "drafts", next));
  }, []);

  return {
    sessions, maxConcurrent, unreadIds, isNewDraft, canUnbindTodo,
    selectSession, createNewSession, sendInNewSession, deleteSession, refreshSessions,
    activeDomain, sessionId, todoId, todoTitle, rollingSummary, archivedCount, messages, updateDraft,
    ensureDefaultSession, input, setInput, attachments, addFiles, removeAttachment, takeAttachments, streaming, sendMessage, stopStreaming, stopBackgroundRun,
    queue, queueSupported, queueAction, queueMessage, removeQueued, editQueued, resumeQueue, steerMessage, steerMode, setSteerMode,
    handoffToSession, syncSubagents,
    clearBoundTodo, updateProposal, updateTaskGroup, decidePermission, launch, engines, enginePref, chooseEnginePref,
    refreshEngines, chatPermissionMode: engines?.chat_permission_mode ?? "review", savingPermissionMode, setChatPermissionMode,
  };
}

export type AskZenoController = ReturnType<typeof useAskZeno>;
