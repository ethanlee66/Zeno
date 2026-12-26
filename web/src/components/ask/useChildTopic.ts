import { useCallback, useState } from "react";
import { ApiError, fetchChildTopic, markChildSeen } from "../../api";
import type { ChildView, DispatchView } from "../../types";
import { usePolling } from "../../utils/usePolling";
import { SESSION_IDLE_POLL_MS, SESSION_POLL_MS } from "./askModelHelpers";
import { isWorking } from "./childTopics";

/** The open child topic with its dispatches; it is marked seen as soon as something new is on screen. */
export function useChildTopic(id: string, listed: ChildView | undefined, onSeen: () => void) {
  const [data, setData] = useState<{ child: ChildView; dispatches: DispatchView[] } | null>(null);
  const [problem, setProblem] = useState<"missing" | "failed" | null>(null);
  const [nonce, setNonce] = useState(0);
  const child = data?.child ?? listed;
  const working = child !== undefined && isWorking(child.state);

  usePolling(async (signal) => {
    try {
      const res = await fetchChildTopic(id, signal);
      if (signal.aborted) return;
      setData({ child: res.child, dispatches: res.dispatches ?? [] });
      setProblem(null);
      if (!res.child.unseen) return;
      await markChildSeen(id);
      onSeen();
    } catch (err) {
      if (!signal.aborted) setProblem(err instanceof ApiError && err.status === 404 ? "missing" : "failed");
    }
    // The topic list may notice a change first: then read again at once.
  }, working ? SESSION_POLL_MS : SESSION_IDLE_POLL_MS, `${id}:${listed?.state ?? ""}:${listed?.updated_at ?? ""}:${nonce}`);

  return { child, dispatches: data?.dispatches ?? [], loaded: data !== null, problem, refresh: useCallback(() => setNonce((n) => n + 1), []) };
}
