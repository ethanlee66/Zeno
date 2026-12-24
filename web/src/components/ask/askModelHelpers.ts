import { tr } from "../../i18n";
import type {
  ActionProposal, ChatActiveRun, ChatAttachmentMeta,
  ChatPermissionMode, ChatPermissionRequestEvent, ChatPermissionStatus, ChatQueue, ChatRecord, ChatRunOrigin,
  ChatSession, ChatSessionSummary, ChatSteerStatus, ChatThoughtRecord, ChatToolRecord, ChatTriageRef, DomainScope, Draft,
  SpawnItem, TaskGroupView, TokenUsage,
} from "../../types";
import { readJsonStorage, stableStringify } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { attachmentUrl, toAskAttachments, type AskAttachment, type ReadyAttachment } from "./chatAttachments";
import { normalizeChatPermissionMode } from "./engineDisplay";

export { normalizeChatPermissionMode };

export interface AskZenoTarget { domain: DomainScope; todoId?: string; title?: string; initialPrompt?: string; nonce?: number; }
export interface AskPermission extends ChatPermissionRequestEvent { expiresAt: number; status: "pending" | "deciding" | ChatPermissionStatus; }
export interface AskSteer { key: string; text: string; status: "pending" | "delivered"; at?: number; }
export type SteerMode = "steer" | "queue";
export interface AskMessage {
  id: string; role: "user" | "assistant" | "system_event" | "subagent_report"; content: string; at: string;
  attachments?: AskAttachment[]; engine?: string; model?: string; chatPermissionMode?: ChatPermissionMode;
  toolCalls?: ChatToolRecord[]; thoughts?: ChatThoughtRecord[]; proposals?: ActionProposal[]; drafts?: Draft[]; permissions?: AskPermission[];
  taskGroups?: TaskGroupView[];
  durationSeconds?: number; usage?: TokenUsage; status: "running" | "done" | "error"; errorText?: string; errorCode?: string;
  busySessionId?: string; channel?: string; eventKind?: string; eventDomain?: string; eventRef?: string; triage?: ChatTriageRef;
  steers?: AskSteer[];
  origin?: ChatRunOrigin; runDomain?: DomainScope;
  handedOff?: boolean;
  runId?: string; spawns?: SpawnItem[];
  /** Position in the whole stored session (archived messages counted), so it survives a compaction. */
  seq?: number;
}
export interface UseAskZenoOptions { onToast: ToastFn; }
export interface SendOptions {
  sessionIdOverride?: string;
  domainOverride?: DomainScope; todoIdOverride?: string;
  attachments?: ReadyAttachment[];
  restoreText?: boolean;
}
export type SendOutcome = "done" | "cancelled" | "failed" | "aborted" | "skipped";
export type HandoffResult = "ok" | "need_domain" | "failed";

export interface RunSteer { key: string; text: string; id?: string; state: "sending" | "pending" | "delivered" | "settled"; }
export interface RunSteers { asstId: string; list: RunSteer[]; early: Map<string, { status: ChatSteerStatus; at?: number }>; finished: boolean; }
export interface RunState {
  ctrl: AbortController; asstId: string; userId: string; session: string; attached: boolean; detached: boolean; lastSeq: number; runId?: string;
  accepted: boolean; completed: boolean; noActiveRun: boolean; busy: boolean; outcome: SendOutcome; steers: RunSteers;
  toolMeta?: Map<string, { name: string; arguments?: Record<string, unknown> }>;
}

export const MAIN_SESSION_ID = "main";
export const STEER_MODE_KEY = "zeno.ask.steerMode";
export const RECONNECT_DELAYS = [400, 1000, 2000, 4000];
export const SESSION_POLL_MS = 2500;
export const SESSION_IDLE_POLL_MS = 20_000;
export const askCtlText = () => tr().ask.ctl;
export const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** Default while-running Enter behavior on live-steer engines (`claude`, `fast_brain`): live steer; non-live-steer engines always default Enter to server FIFO queue. */
export const readSteerMode = (): SteerMode => (readJsonStorage<unknown>(STEER_MODE_KEY, "steer") === "queue" ? "queue" : "steer");

export function generateSessionId(): string {
  const bytes = new Uint8Array(6);
  if (typeof crypto !== "undefined" && typeof crypto.getRandomValues === "function") crypto.getRandomValues(bytes);
  else for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256);
  return `s_${Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")}`;
}

export const sessionLabel = (s: Pick<ChatSessionSummary, "id" | "is_main" | "title">): string =>
  s.is_main || s.id === MAIN_SESSION_ID ? tr().ask.sessions.main : (s.title?.trim() || tr().ask.sessions.untitled);

export const toBubbleAttachment = (sid: string, a: ReadyAttachment): AskAttachment =>
  ({ id: a.meta.id, name: a.meta.name || a.name, url: attachmentUrl(sid, a.meta.id), kind: a.meta.kind, size: a.meta.size });
export const abortError = () => new DOMException("aborted", "AbortError");
export const isAbort = (err: unknown) => err instanceof DOMException && err.name === "AbortError";

export function upsertBy<T>(existing: T[] | undefined, incoming: T[], key: (x: T) => string): T[] {
  const list = [...(existing ?? [])];
  for (const item of incoming) {
    const idx = list.findIndex((x) => key(x) === key(item));
    if (idx === -1) list.push(item); else list[idx] = item;
  }
  return list;
}
export const upsertById = <T extends { id: string }>(existing: T[] | undefined, incoming: T[]) => upsertBy(existing, incoming, (x) => x.id);
export const groupKey = (v: TaskGroupView) => v.group.id;
export const upsertGroups = (existing: TaskGroupView[] | undefined, incoming: TaskGroupView[]) => upsertBy(existing, incoming, groupKey);

export const replaceMessageItem = <K extends "proposals" | "drafts">(list: AskMessage[], key: K, item: NonNullable<AskMessage[K]>[number]) =>
  list.map((m) => {
    const arr = m[key] as Array<{ id: string }> | undefined;
    return arr?.some((x) => x.id === item.id) ? { ...m, [key]: arr.map((x) => (x.id === item.id ? item : x)) } : m;
  });

export const mergeSpawns = (existing: SpawnItem[] | undefined, incoming: SpawnItem[] | undefined): SpawnItem[] | undefined => {
  if (!incoming?.length) return existing;
  const list = [...(existing ?? [])];
  for (const item of incoming) {
    const idx = list.findIndex((x) => x.proposal_id === item.proposal_id);
    if (idx === -1) list.push(item); else list[idx] = { ...list[idx], ...item, state: item.state ?? list[idx].state };
  }
  return list;
};

export const runUserPatch = (user: ChatActiveRun["user"] | undefined): Partial<AskMessage> =>
  user?.role === "subagent_report"
    ? { role: "subagent_report", content: user.text ?? "", runId: user.run_id, spawns: user.spawns?.length ? user.spawns : undefined, attachments: undefined }
    : {};

export function upsertToolCall(
  existing: ChatToolRecord[],
  d: { id?: string; name: string; status: string; ok?: boolean; summary?: string; arguments?: Record<string, unknown>; order?: number; at?: string; duration_ms?: number },
): ChatToolRecord[] {
  const running = d.status === "running";
  const status: ChatToolRecord["status"] = running ? "running" : d.ok === false ? "error" : "complete";
  const idx = running
    ? (d.id ? existing.findIndex((t) => t.id === d.id) : -1)
    : existing.findIndex((t) => (d.id ? t.id === d.id : t.name === d.name && t.status === "running"));
  if (idx === -1) {
    return [
      ...existing,
      {
        id: d.id || `${d.name}-${existing.length + 1}`,
        name: d.name,
        status,
        summary: d.summary,
        arguments: d.arguments,
        order: d.order,
        at: d.at,
        duration_ms: d.duration_ms,
      },
    ];
  }
  const next = [...existing], prev = next[idx];
  next[idx] = {
    ...prev,
    name: d.name || prev.name,
    status,
    summary: d.summary ?? prev.summary,
    arguments: d.arguments && Object.keys(d.arguments).length ? d.arguments : prev.arguments,
    order: d.order ?? prev.order,
    at: d.at ?? prev.at,
    duration_ms: d.duration_ms ?? prev.duration_ms,
  };
  return next;
}

export function upsertThought(
  existing: ChatThoughtRecord[] | undefined,
  d: { id: string; text: string; order?: number; at?: string },
): ChatThoughtRecord[] {
  if (!d.text?.trim()) return existing ?? [];
  const list = [...(existing ?? [])];
  const idx = list.findIndex((t) => t.id === d.id);
  if (idx === -1) {
    list.push({ id: d.id, text: d.text, order: d.order, at: d.at });
    return list;
  }
  const prev = list[idx];
  list[idx] = {
    ...prev,
    text: d.text,
    order: d.order ?? prev.order,
    at: d.at ?? prev.at,
  };
  return list;
}

export const finalizeTurn = (cur: AskMessage, patch: Partial<AskMessage>, toolDoneStatus: ChatToolRecord["status"]): AskMessage => ({
  ...cur, ...patch,
  permissions: (cur.permissions ?? []).map((p) => (p.status === "pending" || p.status === "deciding" ? { ...p, status: "expired" } : p)),
  toolCalls: (cur.toolCalls ?? []).map((tc) => (tc.status === "running" ? { ...tc, status: toolDoneStatus } : tc)),
});

export const abortedTurn = (cur: AskMessage): AskMessage =>
  finalizeTurn(cur, { status: "done", content: cur.content ? `${cur.content}\n\n${askCtlText().cancelledMarker}` : askCtlText().cancelledMarker }, "pending");

const recordToMessage = (s: ChatSession, m: ChatRecord, idx: number): AskMessage => ({
  id: `${s.id}-${(s.archived_count ?? 0) + idx}`, seq: (s.archived_count ?? 0) + idx, role: m.role, content: m.content, at: m.at, attachments: toAskAttachments(s.id, m.attachments), engine: m.engine, model: m.model,
  toolCalls: m.tool_calls, thoughts: m.thoughts?.length ? m.thoughts : undefined, proposals: m.proposals, drafts: m.drafts?.length ? m.drafts : undefined, taskGroups: m.task_groups?.length ? m.task_groups : undefined,
  durationSeconds: m.duration_seconds, usage: m.usage, channel: m.channel, eventKind: m.event_kind, eventDomain: m.event_domain, eventRef: m.event_ref, triage: m.triage,
  runId: m.run_id, spawns: m.spawns?.length ? m.spawns : undefined,
  status: m.error ? "error" : "done", errorText: m.error || undefined, errorCode: m.error_code || undefined,
});

/** Reminders and triage notes are stored in the main chat but never shown in the thread. */
export const isThreadMessage = (m: Pick<AskMessage, "role" | "eventKind">): boolean =>
  !(m.role === "system_event" && (m.eventKind === "reminder" || m.eventKind === "triage"));

export const recordsToMessages = (s: ChatSession): AskMessage[] => {
  const out: AskMessage[] = [];
  let steers: Array<[ChatRecord, number]> = [];
  (s.messages ?? []).forEach((m, idx) => {
    if (m.role === "user" && m.steer) { steers.push([m, idx]); return; }
    if (m.role === "assistant" && steers.length) {
      out.push({ ...recordToMessage(s, m, idx), steers: steers.map(([r, i]) => ({ key: `${s.id}-${i}`, text: r.content, status: "delivered", at: r.steer_at ?? 0 })) });
    } else {
      out.push(...steers.map(([r, i]) => recordToMessage(s, r, i)), recordToMessage(s, m, idx));
    }
    steers = [];
  });
  out.push(...steers.map(([r, i]) => recordToMessage(s, r, i)));
  return out;
};

const HISTORY_ID = "history-";
let historySeq = 0;
/** One page of the main chat's archive; its ids never clash with the live window's. */
export const historyToMessages = (messages: ChatRecord[]): AskMessage[] =>
  recordsToMessages({ id: MAIN_SESSION_ID, messages } as ChatSession).map((m) => ({ ...m, id: `${HISTORY_ID}${historySeq++}`, seq: undefined }));

const recordKey = (m: AskMessage) => [m.role, m.at, m.eventKind ?? "", m.eventRef ?? "", m.content].join("\n");
export function prependHistory(prev: AskMessage[], page: AskMessage[]): AskMessage[] {
  const known = new Set(prev.map(recordKey));
  const fresh = page.filter((m) => !known.has(recordKey(m)));
  return fresh.length ? [...fresh, ...prev] : prev;
}

const shareItem = <T,>(prev: T | undefined, next: T): T => (prev !== undefined && stableStringify(prev) === stableStringify(next) ? prev : next);
const shareItems = <T,>(prev: T[] | undefined, next: T[] | undefined, key: (x: T) => string): T[] | undefined =>
  next?.map((n) => shareItem(prev?.find((p) => key(p) === key(n)), n));

/** The stored version of a shown message: same id, client-only fields kept, unchanged parts by reference (a card resets
 *  its unsaved edits when it receives a new object). */
function adoptRecord(prev: AskMessage, next: AskMessage): AskMessage {
  const merged: AskMessage = {
    ...next, id: prev.id,
    origin: prev.origin, runDomain: prev.runDomain, chatPermissionMode: prev.chatPermissionMode, permissions: prev.permissions, handedOff: prev.handedOff,
    errorText: next.status === "error" ? prev.errorText ?? next.errorText : undefined,
    errorCode: next.status === "error" ? prev.errorCode ?? next.errorCode : undefined,
    proposals: shareItems(prev.proposals, next.proposals, (x) => x.id),
    drafts: shareItems(prev.drafts, next.drafts, (x) => x.id),
    taskGroups: shareItems(prev.taskGroups, next.taskGroups, groupKey),
  };
  return shareItem(prev, merged);
}

/**
 * Shown messages after a (re)load of the same session. Rows keep their identity, including the ones streamed in this
 * page (local ids), so nothing remounts; loaded history and messages compacted away meanwhile stay on top, and the
 * bubbles of a running turn (`live`) stay at the end.
 */
export function mergeReloaded(prev: AskMessage[], s: ChatSession, live: Set<string>): AskMessage[] {
  const archived = s.archived_count ?? 0;
  const next = recordsToMessages(s);
  const bySeq = new Map(prev.filter((m) => m.seq !== undefined).map((m) => [m.seq, m]));
  const local = prev.filter((m) => m.seq === undefined && !m.id.startsWith(HISTORY_ID) && !live.has(m.id));
  let end = local.length;
  for (let i = next.length - 1; i >= 0; i--) {
    const n = next[i], same = bySeq.get(n.seq);
    if (same) {
      if (same.role === n.role) next[i] = adoptRecord(same, n);
      continue;
    }
    for (let j = end - 1; j >= 0; j--) {
      if (local[j].role !== n.role || local[j].content.trim() !== n.content.trim()) continue;
      next[i] = adoptRecord(local[j], n);
      end = j;
      break;
    }
  }
  return [
    ...prev.filter((m) => m.id.startsWith(HISTORY_ID) || (m.seq !== undefined && m.seq < archived)),
    ...next,
    ...prev.filter((m) => live.has(m.id)),
  ];
}

export const newRun = (ctrl: AbortController, asstId: string, userId: string, session: string, attached: boolean): RunState => ({
  ctrl, asstId, userId, session, attached, detached: false, lastSeq: 0, accepted: false, completed: false, noActiveRun: false, busy: false, outcome: "failed",
  steers: { asstId, list: [], early: new Map(), finished: false },
});

export const queuedToComposer = (sid: string, meta: ChatAttachmentMeta, key: string): ReadyAttachment => {
  const kind = meta.kind === "file" ? "file" : "image";
  return {
    key, name: meta.name, kind, size: meta.size, status: "ready",
    previewUrl: kind === "image" ? attachmentUrl(sid, meta.id) : undefined, meta: { ...meta, kind },
  };
};

export const normalizeQueue = (q: ChatQueue | null | undefined): ChatQueue | null =>
  q && typeof q === "object" ? { items: Array.isArray(q.items) ? q.items : [], paused: Boolean(q.paused), pause_reason: q.pause_reason ?? null } : null;
