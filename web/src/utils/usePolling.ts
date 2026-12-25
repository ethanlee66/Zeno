import { useEffect, useRef } from "react";

/**
 * Runs `poll` at once and then every `intervalMs`; `null` pauses. Calls never overlap. `signal` aborts on unmount, on
 * pause and when `restartKey` changes (which starts over at once): pass it to the request and drop the result once
 * `signal.aborted`. `poll` need not be memoized and handles its own errors.
 */
export function usePolling(poll: (signal: AbortSignal) => Promise<void>, intervalMs: number | null, restartKey?: string | number): void {
  const latest = useRef(poll);
  latest.current = poll;
  useEffect(() => {
    if (intervalMs === null) return;
    const run = new AbortController();
    let busy = false;
    const tick = async () => {
      if (busy) return;
      busy = true;
      try { await latest.current(run.signal); } catch { /* the next call tries again */ } finally { busy = false; }
    };
    void tick();
    const timer = window.setInterval(() => void tick(), intervalMs);
    return () => { window.clearInterval(timer); run.abort(); };
  }, [intervalMs, restartKey]);
}
