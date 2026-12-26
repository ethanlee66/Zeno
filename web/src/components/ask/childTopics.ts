import type { ChatSessionSummary, ChildState, ChildView, SpawnState } from "../../types";

/** How a piece of work is shown: `result` = finished and not opened yet, `done` = finished and seen. */
export type TopicStatus = "queued" | "running" | "needs_owner" | "result" | "done" | "failed" | "stopped" | "expired";

const STATUS: Record<SpawnState, TopicStatus> = {
  waiting: "queued", queued: "queued", sending: "running", running: "running", needs_owner: "needs_owner",
  completed: "done", failed: "failed", not_started: "failed", stopped: "stopped", superseded: "stopped",
  cancelled: "stopped", expired: "expired",
};

export function childStatus(c: Pick<ChildView, "state" | "unseen">): TopicStatus {
  return c.state === "completed" && c.unseen ? "result" : STATUS[c.state];
}

/** Status of a dispatch in a reply. A turn the owner took over shows the state of the owner's own turn. */
export function dispatchStatus(state: SpawnState, child?: Pick<ChildView, "state" | "unseen">): TopicStatus {
  if (child && (state === "superseded" || (state === "completed" && child.state === "completed"))) return childStatus(child);
  return STATUS[state];
}

export const isUnfinished = (state: SpawnState | ChildState): boolean =>
  state === "waiting" || state === "queued" || state === "sending" || state === "running" || state === "needs_owner";
export const isWorking = (state: SpawnState | ChildState): boolean => isUnfinished(state) && state !== "needs_owner";
/** Only these can be sent again. */
export const canRetryDispatch = (state: SpawnState): boolean => state === "failed" || state === "not_started" || state === "stopped";

/** Splits a source topic's children, in dispatch order: those always listed, and the ones behind "N done". */
export function foldChildren(children: ChildView[], openId?: string): { shown: ChildView[]; folded: ChildView[] } {
  const shown: ChildView[] = [], folded: ChildView[] = [];
  for (const c of children) (isUnfinished(c.state) || c.state === "failed" || c.unseen || c.id === openId ? shown : folded).push(c);
  return { shown, folded };
}

/** The one status that stands for all of them when the list is folded away; null when nothing asks for a look. */
export function childrenSummary(children: ChildView[]): "needs_owner" | "running" | "failed" | "result" | null {
  if (children.some((c) => c.state === "needs_owner")) return "needs_owner";
  if (children.some((c) => isWorking(c.state))) return "running";
  if (children.some((c) => c.state === "failed" && c.unseen)) return "failed";
  return children.some((c) => c.unseen) ? "result" : null;
}

export const allChildren = (sessions: ChatSessionSummary[]): ChildView[] => sessions.flatMap((s) => s.children ?? []);
