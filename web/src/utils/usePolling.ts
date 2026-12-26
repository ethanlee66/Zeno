import { useEffect, useRef } from "react";

/**
 * When to call: every so many milliseconds; `"focus"`: at once and whenever the owner comes back to the window;
 * `"once"`: a single time; `null`: never. A hidden page waits until it is shown.
 */
export type PollWhen = number | "focus" | "once" | null;

/**
 * Runs `poll` at once and then as `when` says. Calls never overlap. `signal` aborts on unmount, on pause and when
 * `restartKey` changes (which starts over at once): pass it to the request and drop the result once `signal.aborted`.
 * `poll` need not be memoized and handles its own errors.
 */
export function usePolling(poll: (signal: AbortSignal) => Promise<void>, when: PollWhen, restartKey?: string | number): void {
  const latest = useRef(poll);
  latest.current = poll;
  useEffect(() => {
    if (when === null) return;
    const run = new AbortController();
    let busy = false, done = false;
    const tick = async () => {
      if (busy || done || document.hidden) return;
      busy = true;
      done = when === "once";
      try { await latest.current(run.signal); } catch { /* the next call tries again */ } finally { busy = false; }
    };
    const onShown = () => void tick();
    void tick();
    const timer = typeof when === "number" ? window.setInterval(onShown, when) : undefined;
    document.addEventListener("visibilitychange", onShown);
    if (when === "focus") window.addEventListener("focus", onShown);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onShown);
      window.removeEventListener("focus", onShown);
      run.abort();
    };
  }, [when, restartKey]);
}
