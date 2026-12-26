import { useCallback, useMemo, useState } from "react";
import { scopeKey, type SessionScope } from "../../utils/sessionScope";
import { useT } from "../../i18n";
import type { AgentSessionController } from "../session";
import { changesTotals, openAtFirst } from "./codeChanges";
import { useChangesFeed } from "./useChangesFeed";

const NO_FILES: string[] = [];

/**
 * Whether the owner looks at what a session changed instead of the conversation, and which files are open. Kept per
 * session: opening another one starts at the conversation again. `controller` and `placeholder` go to the message
 * box: a message sent from the changes shows the conversation again.
 */
export function useCodeChanges({ scope, session, controller, placeholder }: {
  scope: SessionScope;
  session: AgentSessionController;
  /** The message box as it would be without the changes. */
  controller: AgentSessionController;
  placeholder?: string;
}) {
  const t = useT().changes;
  const key = scopeKey(scope);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- callers build the scope on every render; `key` is all of it
  const stableScope = useMemo(() => scope, [key]);
  const [view, setView] = useState<{ key: string; open: boolean; files: string[] | null }>({ key, open: false, files: null });
  if (view.key !== key) setView({ key, open: false, files: null });

  const running = session.effectiveRunning || session.sending;
  const { repos, apps, refresh } = useChangesFeed(stableScope, {
    active: session.proposalsLoaded && session.sessionProposals.length > 0, live: view.open && running,
  });
  const available = repos.length > 0;
  // Nothing left to look at: stay with the conversation, also when something is changed again later.
  if (view.open && view.key === key && !available) setView({ ...view, open: false });
  const open = available && view.open;

  const show = () => {
    setView({ key, open: true, files: view.files ?? openAtFirst(repos) });
    refresh();
  };
  const hide = () => setView((v) => ({ ...v, open: false }));
  const toggleFile = useCallback((file: string) => setView((v) => {
    const files = v.files ?? NO_FILES;
    return { ...v, files: files.includes(file) ? files.filter((f) => f !== file) : [...files, file] };
  }), []);

  const { handleTurnSettled } = session;
  const onTurnSettled = useCallback(() => {
    handleTurnSettled();
    refresh();
  }, [handleTurnSettled, refresh]);
  const totals = useMemo(() => changesTotals(repos), [repos]);

  return {
    key, scope: stableScope, repos, apps, totals,
    available, open, running, show, hide,
    openFiles: view.files ?? NO_FILES, toggleFile, onTurnSettled,
    controller: open ? {
      ...controller,
      submit: (...args: Parameters<AgentSessionController["submit"]>) => { hide(); return controller.submit(...args); },
      sendSuggestion: () => { hide(); controller.sendSuggestion(); },
    } : controller,
    placeholder: placeholder ?? (open ? t.placeholder : undefined),
  };
}

export type CodeChanges = ReturnType<typeof useCodeChanges>;
