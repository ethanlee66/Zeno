import { useCallback, useState } from "react";
import { fetchCodeChanges } from "../../api";
import type { ChangedRepo, ChangesApp, CodeChangesResponse } from "../../types";
import { errMsg } from "../../utils/common";
import { reuseUnchanged } from "../../utils/polled";
import { scopeKey, type SessionScope } from "../../utils/sessionScope";
import { usePolling, type PollWhen } from "../../utils/usePolling";

const NO_REPOS: ChangedRepo[] = [];
const NO_APPS: ChangesApp[] = [];

/**
 * What a session changed in code. It is read as `when` says and on `refresh()`; every reading costs several git
 * commands. `running`: a turn was at work at the last reading. Unchanged files keep their identity
 * from one answer to the next. `failed` is why there is no answer yet; a later failure keeps the last answer.
 */
export function useChangesFeed(scope: SessionScope, when: PollWhen | ((running: boolean) => PollWhen)) {
  const key = scopeKey(scope);
  const [answer, setAnswer] = useState<{ key: string; res: CodeChangesResponse } | null>(null);
  const [problem, setProblem] = useState<{ key: string; why: string } | null>(null);
  const [round, setRound] = useState(0);
  const known = answer?.key === key ? answer.res : null;
  const running = known?.running ?? false;
  usePolling(async (signal) => {
    try {
      const res = await fetchCodeChanges(scope, signal);
      if (signal.aborted) return;
      setAnswer((prev) => {
        const kept = reuseUnchanged(prev?.res, res);
        return prev?.key === key && prev.res === kept ? prev : { key, res: kept };
      });
    } catch (err) {
      const why = errMsg(err, "");
      if (!signal.aborted) setProblem((prev) => (prev?.key === key && prev.why === why ? prev : { key, why }));
    }
  }, typeof when === "function" ? when(running) : when, `${key}:${round}`);

  const refresh = useCallback(() => setRound((n) => n + 1), []);
  return {
    repos: known?.repos ?? NO_REPOS, apps: known?.apps ?? NO_APPS, refresh,
    loaded: known !== null, failed: !known && problem?.key === key ? problem.why : null,
  };
}
