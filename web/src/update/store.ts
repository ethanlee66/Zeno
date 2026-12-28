import { useSyncExternalStore } from "react";
import type { ZenoUpdateState } from "../types";

let current: ZenoUpdateState | null = null;
const listeners = new Set<() => void>();

export function setUpdateWindowState(next: ZenoUpdateState | null): void {
  current = next;
  for (const fn of listeners) fn();
}

export function getUpdateWindowState(): ZenoUpdateState | null {
  return current;
}

const subscribe = (fn: () => void) => {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
};

export function useUpdateWindowState(): ZenoUpdateState | null {
  return useSyncExternalStore(subscribe, getUpdateWindowState, getUpdateWindowState);
}
