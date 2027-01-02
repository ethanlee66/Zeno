import { createContext, useCallback, useContext, useMemo, useRef, useState } from "react";
import { hideChildTopic, renameChildTopic, retryDispatch, stopDispatch } from "../../api";
import { tr } from "../../i18n";
import type { LogoStyle } from "../../logo/logoStyle";
import type { ChatSessionSummary, ChildView, DomainId } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { allChildren, isWorking } from "./childTopics";

/** What the workspace shows instead of the chat: a child topic, a crew's member, or the session of a task from an old message. */
export type OpenTopic =
  | { kind: "child"; id: string }
  /** A crew's member that got no work yet, so there is no child topic. */
  | { kind: "member"; crewId: string; memberId: string }
  | { kind: "old"; domain: DomainId; proposalId: string; title: string };

/** Child topics of every source topic, the one that is open, and what can be done with them. */
export function useChildTopics({ sessions, refreshSessions, onToast }: {
  sessions: ChatSessionSummary[]; refreshSessions: () => Promise<unknown>; onToast: ToastFn;
}) {
  const [open, setOpen] = useState<OpenTopic | null>(null);
  const openRef = useRef(open);
  openRef.current = open;
  const children = useMemo(() => allChildren(sessions), [sessions]);
  const byId = useMemo(() => new Map(children.map((c) => [c.id, c])), [children]);

  const openChild = useCallback((id: string) => setOpen({ kind: "child", id }), []);
  const openOld = useCallback((domain: DomainId, proposalId: string, title: string) => setOpen({ kind: "old", domain, proposalId, title }), []);
  const openMember = useCallback((crewId: string, memberId: string) => setOpen({ kind: "member", crewId, memberId }), []);
  const close = useCallback(() => setOpen(null), []);

  const run = useCallback(async (work: () => Promise<unknown>, failed: string, done?: string): Promise<boolean> => {
    try {
      await work();
      if (done) onToast(done);
      return true;
    } catch (err) {
      onToast(errMsg(err, failed), { tone: "error" });
      return false;
    } finally {
      // Also after a failure: the list then shows the state the action ran into.
      void refreshSessions();
    }
  }, [onToast, refreshSessions]);

  const stop = useCallback((dispatchId: string) => { const t = tr().ask.topics; return run(() => stopDispatch(dispatchId), t.stopFailed, t.stopped); }, [run]);
  const retry = useCallback((dispatchId: string) => { const t = tr().ask.topics; return run(() => retryDispatch(dispatchId), t.retryFailed, t.retried); }, [run]);
  const rename = useCallback((id: string, title: string) => run(() => renameChildTopic(id, title), tr().ask.topics.renameFailed), [run]);
  const remove = useCallback(async (id: string) => {
    const t = tr().ask.topics;
    const ok = await run(() => hideChildTopic(id), t.removeFailed, t.removed);
    if (ok) setOpen((cur) => (cur?.kind === "child" && cur.id === id ? null : cur));
    return ok;
  }, [run]);

  return {
    open, openRef, children, byId, working: children.some((c) => isWorking(c.state)),
    openChild, openMember, openOld, close, stop, retry, rename, remove,
  };
}

export type ChildTopics = ReturnType<typeof useChildTopics>;

/** For the rows inside replies, which are memoized and must still follow the live list. */
export interface TopicActions extends Pick<ChildTopics, "openChild" | "openOld" | "stop" | "retry"> {
  byId: ReadonlyMap<string, ChildView>;
  /** The logo of a crew's member, by its child topic. */
  memberLook: (childId: string, memberId: string) => LogoStyle;
  /** Shows the plan of a child topic above the message box. */
  viewPlan: (childId: string) => void;
}

const TopicActionsContext = createContext<TopicActions | null>(null);
export const TopicActionsProvider = TopicActionsContext.Provider;
export function useTopicActions(): TopicActions {
  const value = useContext(TopicActionsContext);
  if (!value) throw new Error("TopicActionsProvider is missing");
  return value;
}
