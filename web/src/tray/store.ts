import { useSyncExternalStore } from "react";
import type { ToastOptions } from "../utils/toast";
import type { Attention, WaitingItem } from "./types";

interface Notice extends ToastOptions { id: number; text: string }
interface TrayState {
  attention: Attention | null;
  /** Counts the openings: the orb rolls in and the first item is open again. */
  shown: number;
  /** Items answered here, by when. They fold away at once; the next reading leaves them out. */
  settled: Record<string, number>;
  /** Counts what the owner got done here: the orb hops. */
  hops: number;
  notice: Notice | null;
}

/** An item still listed this long after it was answered has something new to ask. */
const SETTLED_MS = 4_000;

let state: TrayState = { attention: null, shown: 0, settled: {}, hops: 0, notice: null };
const listeners = new Set<() => void>();
function set(patch: Partial<TrayState>) {
  state = { ...state, ...patch };
  for (const fn of listeners) fn();
}
const subscribe = (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn); }; };

export const trayState = (): TrayState => state;
export const useTray = (): TrayState => useSyncExternalStore(subscribe, trayState);

export function itemKey({ kind, action }: WaitingItem): string {
  return `${kind}:${typeof action === "string" ? action : JSON.stringify(action)}`;
}

/** Without an answer of the service the last one stays: "nothing" would read as "all done". */
export function setAttention(next: Attention | null, now = Date.now()): void {
  const attention = next ?? state.attention;
  const listed = new Set(attention?.waiting.map(itemKey));
  set({ attention, settled: Object.fromEntries(Object.entries(state.settled).filter(([k, at]) => listed.has(k) && now - at < SETTLED_MS)) });
}
export const panelShown = (): void => set({ shown: state.shown + 1, notice: null });

export function settle(item: WaitingItem): void {
  set({ settled: { ...state.settled, [itemKey(item)]: Date.now() }, hops: state.hops + 1 });
  window.zenoDesktop?.panel?.refresh();
}

export function todoAdded(): void {
  set({ hops: state.hops + 1 });
  window.zenoDesktop?.panel?.refresh();
}

let notices = 0;
export const notify = (text: string, opts?: ToastOptions): void => set({ notice: { ...opts, id: ++notices, text } });
export const clearNotice = (): void => set({ notice: null });
