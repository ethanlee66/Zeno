import { useCallback, useEffect, useSyncExternalStore } from "react";
import { loadEngines } from "./api";
import { useReachable } from "./hooks";
import type { Engines } from "./logic/engine.ts";

/** The models the computer offers. In memory only; `null` until they were read. */
let known: Engines | null = null;
let reading: Promise<void> | null = null;
/** Goes up when the phone is unpaired; an answer from before does not count. */
let life = 0;
const listeners = new Set<() => void>();
function show(next: Engines | null): void {
  known = next;
  listeners.forEach((l) => l());
}
const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => void listeners.delete(l);
};

function read(): Promise<void> {
  if (reading) return reading;
  const asked = life;
  const mine = loadEngines().then((next) => {
    if (asked !== life) return;
    reading = null;
    if (next) show(next);
  });
  reading = mine;
  return mine;
}
export function forgetEngines(): void {
  life++;
  reading = null;
  show(null);
}

export function useEngines(): { engines: Engines | null; refresh: () => void } {
  const engines = useSyncExternalStore(subscribe, () => known);
  const reachable = useReachable();
  const missing = engines === null;
  useEffect(() => {
    if (missing && reachable) void read();
  }, [missing, reachable]);
  return { engines, refresh: useCallback(() => void read(), []) };
}
