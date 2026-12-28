import { useCallback, useMemo } from "react";
import { useT } from "../../i18n";
import { scopeKey, type SessionScope } from "../../utils/sessionScope";
import type { ToastFn } from "../../utils/useTodoActions";
import type { AgentSessionController } from "../session";
import { openChangesWindow } from "./changesWindow";
import { changesTotals } from "./totals";
import { useChangesFeed } from "./useChangesFeed";

/** How much a session changed in code, for its conversation; `show` opens the changes in their own window. */
export function useCodeChanges({ scope, title, session, onToast }: {
  scope: SessionScope;
  /** Of the to-do or topic, for the title bar of the window. */
  title: string;
  session: AgentSessionController;
  onToast?: ToastFn;
}) {
  const t = useT().changes;
  const key = scopeKey(scope);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- callers build the scope on every render; `key` is all of it
  const stableScope = useMemo(() => scope, [key]);
  const { repos, refresh } = useChangesFeed(stableScope, session.proposalsLoaded && session.sessionProposals.length > 0 ? "focus" : null);

  const { handleTurnSettled } = session;
  const onTurnSettled = useCallback(() => {
    handleTurnSettled();
    refresh();
  }, [handleTurnSettled, refresh]);
  const totals = useMemo(() => changesTotals(repos), [repos]);
  const show = () => void openChangesWindow(stableScope, title).then((ok) => { if (!ok) onToast?.(t.windowFailed, { tone: "error" }); });

  return { repos, totals, available: repos.length > 0, running: session.effectiveRunning || session.sending, show, onTurnSettled };
}

export type CodeChanges = ReturnType<typeof useCodeChanges>;
