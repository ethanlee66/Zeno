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
const MAX_ENTRIES = 300;
const keyOf = (t: TodoRef) => `${t.domain}:${t.id}`;

function readStored(): SeenStore | null {
  const raw = readJsonStorage<Partial<SeenStore> | null>(STORAGE_KEY, null);
  return raw && typeof raw.base === "number" && raw.seen && typeof raw.seen === "object" ? { base: raw.base, seen: raw.seen } : null;
}

let store: SeenStore | null = null;
const listeners = new Set<() => void>();
const notify = () => { for (const l of Array.from(listeners)) l(); };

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

function onStorage(e: StorageEvent) {
  if (e.key !== STORAGE_KEY) return;
  store = readStored() ?? store;
  notify();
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

/** Changes whenever something was marked as seen; use it as a dependency of `hasUnseenReply` results. */
export const useReplySeen = (): unknown => useSyncExternalStore(subscribe, current);

function subscribeVisibility(fn: () => void): () => void {
  document.addEventListener("visibilitychange", fn);
  return () => document.removeEventListener("visibilitychange", fn);
}
export const useDocumentVisible = (): boolean => useSyncExternalStore(subscribeVisibility, () => document.visibilityState === "visible");
