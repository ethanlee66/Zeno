import { useCallback, useState } from "react";
import { fetchCodeChanges } from "../../api";
import type { ChangedRepo, ChangesApp, CodeChangesResponse } from "../../types";
import { reuseUnchanged } from "../../utils/polled";
import { scopeKey, type SessionScope } from "../../utils/sessionScope";
import { usePolling } from "../../utils/usePolling";

const LIVE_POLL_MS = 5000;
const NO_REPOS: ChangedRepo[] = [];
const NO_APPS: ChangesApp[] = [];

/**
 * What a session changed in code. It is read when the session opens, when the owner comes back to the window, on
 * `refresh()`, and every few seconds while `live`. Unchanged files keep their identity from one answer to the next.
 */
export function useChangesFeed(scope: SessionScope, { active, live }: { active: boolean; live: boolean }) {
  const key = scopeKey(scope);
  const [answer, setAnswer] = useState<{ key: string; res: CodeChangesResponse } | null>(null);
  const [round, setRound] = useState(0);
  usePolling(async (signal) => {
    const res = await fetchCodeChanges(scope, signal);
    if (signal.aborted) return;
    setAnswer((prev) => {
      const kept = reuseUnchanged(prev?.res, res);
      return prev?.key === key && prev.res === kept ? prev : { key, res: kept };
    });
  }, active ? (live ? LIVE_POLL_MS : "focus") : null, `${key}:${round}`);

  const known = answer?.key === key ? answer.res : null;
  const refresh = useCallback(() => setRound((n) => n + 1), []);
  return { repos: known?.repos ?? NO_REPOS, apps: known?.apps ?? NO_APPS, refresh };
}
