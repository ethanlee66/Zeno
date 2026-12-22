import { useCallback, useRef, useState } from "react";
import { fetchLogSources, type LogSourcesResponse } from "../../logsApi";

/** Log source list with error counts. `null` until the first load succeeds; a failed reload keeps the last list. */
export function useLogInventory() {
  const [inventory, setInventory] = useState<LogSourcesResponse | null>(null);
  const ctrlRef = useRef<AbortController | null>(null);

  const cancel = useCallback(() => ctrlRef.current?.abort(), []);
  const reload = useCallback(() => {
    ctrlRef.current?.abort();
    const ctrl = new AbortController();
    ctrlRef.current = ctrl;
    fetchLogSources(ctrl.signal)
      .then((res) => { if (!ctrl.signal.aborted) setInventory(res); })
      .catch(() => {});
  }, []);

  return { inventory, reload, cancel };
}

/** Log to open for a service: one with recent errors first, else the most recently written, else its first source. */
export function pickLogSource(inventory: LogSourcesResponse | null, daemonKey: string): string {
  const own = (inventory?.sources ?? []).filter((s) => s.daemon_key === daemonKey);
  const time = (at: string | null) => (at ? Date.parse(at) || 0 : 0);
  const existing = own.filter((s) => s.exists).sort((a, b) => time(b.updated_at) - time(a.updated_at));
  return (existing.find((s) => s.error_count > 0) ?? existing[0] ?? own[0])?.id ?? "events";
}
