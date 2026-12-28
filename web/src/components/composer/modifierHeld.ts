import { useSyncExternalStore } from "react";

const listeners = new Set<() => void>();
let held = false;

function setHeld(next: boolean) {
  if (next === held) return;
  held = next;
  for (const fn of Array.from(listeners)) fn();
}
const onKey = (e: KeyboardEvent) => setHeld(e.metaKey || e.ctrlKey);
const onBlur = () => setHeld(false);

function subscribe(fn: () => void): () => void {
  if (!listeners.size) {
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("keyup", onKey, true);
    window.addEventListener("blur", onBlur);
  }
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
    if (listeners.size) return;
    window.removeEventListener("keydown", onKey, true);
    window.removeEventListener("keyup", onKey, true);
    window.removeEventListener("blur", onBlur);
    held = false;
  };
}

/** True while ⌘ or Ctrl is down. */
export const useModifierHeld = (): boolean => useSyncExternalStore(subscribe, () => held);
