import { useSyncExternalStore } from "react";
import { readJsonStorage, writeJsonStorage } from "../../utils/common";
import type { SteerMode } from "./sendAction";

const STORAGE_KEY = "zeno.ask.steerMode";
const listeners = new Set<() => void>();
let mode: SteerMode = readJsonStorage<unknown>(STORAGE_KEY, "steer") === "queue" ? "queue" : "steer";

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

export function setSteerMode(next: SteerMode): void {
  mode = next;
  writeJsonStorage(STORAGE_KEY, next);
  for (const fn of Array.from(listeners)) fn();
}

export const useSteerMode = (): SteerMode => useSyncExternalStore(subscribe, () => mode);
