import { useSyncExternalStore } from "react";
import type { TodoItem, TodoWorkbenchSummary } from "../types";
import { readJsonStorage, writeJsonStorage } from "./common";

/** Which finished session turns the owner has already looked at, per to-do (this browser only). */
interface SeenStore {
  /** Everything that finished up to here counts as seen: the first run, and entries dropped from `seen`. */
  base: number;
  seen: Record<string, number>;
}
type TodoRef = Pick<TodoItem, "domain" | "id">;

const STORAGE_KEY = "zeno.todo.replySeen";
const DISMISSED_KEY = "zeno.todo.handoffDismissed";
const MAX_ENTRIES = 300;
const keyOf = (t: TodoRef) => `${t.domain}:${t.id}`;

interface DismissedStore {
  /** Maps `domain:id` to the dismissed finished-turn token + dismiss time for LRU capping. */
  items: Record<string, { token: string; at: number }>;
}

interface Snapshot {
  seen: SeenStore;
  dismissed: DismissedStore;
}

function readStored(): SeenStore | null {
  const raw = readJsonStorage<Partial<SeenStore> | null>(STORAGE_KEY, null);
  return raw && typeof raw.base === "number" && raw.seen && typeof raw.seen === "object" ? { base: raw.base, seen: raw.seen } : null;
}

function readDismissed(): DismissedStore {
  const raw = readJsonStorage<Partial<DismissedStore> | null>(DISMISSED_KEY, null);
  const items: Record<string, { token: string; at: number }> = {};
  if (raw && raw.items && typeof raw.items === "object") {
    for (const [k, v] of Object.entries(raw.items)) {
      if (v && typeof v === "object" && typeof v.token === "string" && typeof v.at === "number") {
        items[k] = { token: v.token, at: v.at };
      }
    }
  }
  return { items };
}

let store: SeenStore | null = null;
let dismissedStore: DismissedStore | null = null;
let snap: Snapshot | null = null;
const listeners = new Set<() => void>();
const notify = () => { snap = null; for (const l of Array.from(listeners)) l(); };

function current(): SeenStore {
  if (!store) {
    store = readStored();
    if (!store) {
      store = { base: Date.now(), seen: {} };
      writeJsonStorage(STORAGE_KEY, store);
    }
  }
  return store;
}

function currentDismissed(): DismissedStore {
  if (!dismissedStore) { dismissedStore = readDismissed(); tellDesktop(dismissedStore); }
  return dismissedStore;
}

/** The tray counts finished turns while no console is open, so the desktop app keeps a copy. */
function tellDesktop({ items }: DismissedStore) {
  void window.zenoDesktop?.setDismissedTurns?.(Object.fromEntries(Object.entries(items).map(([k, v]) => [k, v.token])));
}

function snapshot(): Snapshot {
  if (!snap) snap = { seen: current(), dismissed: currentDismissed() };
  return snap;
}

function onStorage(e: StorageEvent) {
  if (e.key === STORAGE_KEY) {
    store = readStored() ?? store;
    notify();
  } else if (e.key === DISMISSED_KEY) {
    dismissedStore = readDismissed();
    notify();
  }
}

function subscribe(fn: () => void): () => void {
  if (!listeners.size) window.addEventListener("storage", onStorage);
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
    if (!listeners.size) window.removeEventListener("storage", onStorage);
  };
}

/** When the to-do's last turn finished with a reply; null while it runs, failed or was stopped. */
export function replyFinishedAt(wb?: TodoWorkbenchSummary | null): number | null {
  if (wb?.session_status?.toLowerCase() !== "completed" || !wb.finished_at) return null;
  const ms = Date.parse(wb.finished_at);
  return Number.isNaN(ms) ? null : ms;
}

export function hasUnseenReply(t: TodoRef, wb?: TodoWorkbenchSummary | null): boolean {
  const at = replyFinishedAt(wb);
  if (at === null) return false;
  const { base, seen } = current();
  return at > Math.max(base, seen[keyOf(t)] ?? 0);
}

export function markReplySeen(t: TodoRef, wb?: TodoWorkbenchSummary | null): void {
  const at = replyFinishedAt(wb);
  if (at === null || !hasUnseenReply(t, wb)) return;
  const latest = readStored() ?? current();
  const entries = Object.entries({ ...latest.seen, [keyOf(t)]: at }).sort((a, b) => b[1] - a[1]);
  const dropped = entries.slice(MAX_ENTRIES);
  store = { base: Math.max(latest.base, dropped[0]?.[1] ?? 0), seen: Object.fromEntries(entries.slice(0, MAX_ENTRIES)) };
  writeJsonStorage(STORAGE_KEY, store);
  notify();
}

const pageStart = Date.now();
const announced = new Map<string, number>();

/** A reply that finished while this page was open and whose arrival was not shown on its row yet. */
export function isFreshReply(t: TodoRef, wb?: TodoWorkbenchSummary | null): boolean {
  const at = replyFinishedAt(wb);
  if (at === null || at <= Math.max(pageStart, announced.get(keyOf(t)) ?? 0)) return false;
  return !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

export function markReplyAnnounced(t: TodoRef, wb?: TodoWorkbenchSummary | null): void {
  const at = replyFinishedAt(wb);
  if (at === null) return;
  announced.set(keyOf(t), at);
  store = { ...current() };
  notify();
}

/** Token for a finished or failed agent turn so moving it back to to-dos only hides that turn;
 *  a newer turn (new finished_at, new proposal_id, or changed status) brings it back into "Your turn". */
function finishedTurnToken(wb?: TodoWorkbenchSummary | null): string | null {
  if (!wb) return null;
  if (wb.finished_at) return `t:${wb.finished_at}`;
  if (wb.proposal_id) return `p:${wb.proposal_id}:${wb.session_status ?? wb.proposal_status ?? ""}`;
  return null;
}

export function isHandoffDismissed(t: TodoRef, wb?: TodoWorkbenchSummary | null): boolean {
  const token = finishedTurnToken(wb);
  if (!token) return false;
  return currentDismissed().items[keyOf(t)]?.token === token;
}

/** Moves a finished/failed to-do out of "Your turn" back into regular to-dos until a newer turn settles.
 *  Returns the previously stored token (or null) so the caller can undo cleanly. */
export function dismissHandoff(t: TodoRef, wb?: TodoWorkbenchSummary | null): string | null {
  const token = finishedTurnToken(wb);
  const k = keyOf(t);
  const latest = readDismissed();
  const prev = latest.items[k]?.token ?? null;
  if (!token) return prev;
  markReplySeen(t, wb);
  const nextItems = { ...latest.items, [k]: { token, at: Date.now() } };
  const trimmed = Object.entries(nextItems).sort((a, b) => b[1].at - a[1].at).slice(0, MAX_ENTRIES);
  dismissedStore = { items: Object.fromEntries(trimmed) };
  writeJsonStorage(DISMISSED_KEY, dismissedStore);
  tellDesktop(dismissedStore);
  notify();
  return prev;
}

export function restoreHandoff(t: TodoRef, prevToken: string | null): void {
  const k = keyOf(t);
  const latest = readDismissed();
  const nextItems = { ...latest.items };
  if (prevToken) nextItems[k] = { token: prevToken, at: Date.now() };
  else delete nextItems[k];
  dismissedStore = { items: nextItems };
  writeJsonStorage(DISMISSED_KEY, dismissedStore);
  tellDesktop(dismissedStore);
  notify();
}

/** Changes whenever something was marked as seen, announced, or moved back to to-dos. */
export const useReplySeen = (): unknown => useSyncExternalStore(subscribe, snapshot);

function subscribeVisibility(fn: () => void): () => void {
  document.addEventListener("visibilitychange", fn);
  return () => document.removeEventListener("visibilitychange", fn);
}
export const useDocumentVisible = (): boolean => useSyncExternalStore(subscribeVisibility, () => document.visibilityState === "visible");
