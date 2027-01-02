/** Child topics: the work Zeno handed out from a chat (`GET /api/chat/sessions`, `GET /api/chat/child`). */

import { list, obj, str, type Json } from "./model.ts";

/** `note`: what it is at, where the state does not say enough. `failed`: its work did not pass. */
export interface Member {
  id: string;
  name: string;
  note: string | null;
  failed: boolean;
}
/** `state`: `queued`, `running`, `needs_owner`, `completed`, `failed` or `stopped`. */
export interface Child {
  id: string;
  /** The chat it was handed out from. */
  parent: string;
  isTodo: boolean;
  title: string;
  domain: string;
  todoId: string | null;
  /** Its session; `null` until that has started. */
  taskId: string | null;
  state: string;
  reason: string;
  unseen: boolean;
  createdAt: number;
  updatedAt: string;
  /** The member of a crew this is the work of. */
  member: Member | null;
}
/** One instruction of Zeno's. `state`: finer than that of the topic, e.g. `waiting` or `not_started`. */
export interface Dispatch {
  id: string;
  message: string;
  state: string;
  reason: string;
}
export interface ChildPage {
  child: Child;
  /** The newest one last. */
  dispatches: Dispatch[];
}

function parseMember(raw: unknown): Member | null {
  const m = obj(raw);
  const id = str(m.id);
  return id ? { id, name: str(m.name).trim(), note: str(m.note).trim() || null, failed: m.failed === true } : null;
}
function parseChild(raw: unknown): Child | null {
  const c = obj(raw);
  const id = str(c.id);
  if (!id) return null;
  return {
    id,
    parent: str(c.parent_chat),
    isTodo: c.kind === "todo",
    title: str(c.title).trim(),
    domain: str(c.domain),
    todoId: str(c.todo_id) || null,
    taskId: str(c.proposal_id) || null,
    state: str(c.state),
    reason: str(c.reason).trim(),
    unseen: c.unseen === true,
    createdAt: Date.parse(str(c.created_at)) || 0,
    updatedAt: str(c.updated_at),
    member: parseMember(c.member),
  };
}
export const parseChildren = (raw: unknown): Child[] => list(raw).flatMap((c) => parseChild(c) ?? []);

export function parseChildPage(body: Json): ChildPage | null {
  const child = parseChild(body.child);
  if (!child) return null;
  const dispatches = list(body.dispatches)
    .map(obj)
    .filter((d) => str(d.id))
    .map((d) => ({ id: str(d.id), message: str(d.message).trim(), state: str(d.state), reason: str(d.reason).trim() }));
  return { child, dispatches };
}

/** What still goes on by itself, for topics and single instructions alike. */
export const isUnderway = (state: string): boolean => ["waiting", "queued", "sending", "running"].includes(state);
const isOver = (c: Child): boolean => c.state === "completed" || c.state === "stopped";
/** What is over and was looked at steps back; everything else (and any currently open child) stays in view. */
export function foldChildren(children: readonly Child[], keepId?: string | null): { shown: Child[]; done: Child[] } {
  const isDone = (c: Child) => isOver(c) && !c.unseen && c.id !== keepId;
  return { shown: children.filter((c) => !isDone(c)), done: children.filter(isDone) };
}

/** Those with a plan the owner has to decide on. */
export const plansOf = (children: readonly Child[]): (Child & { taskId: string })[] =>
  children.flatMap((c) => (c.state === "needs_owner" && c.taskId ? { ...c, taskId: c.taskId } : []));

export const canRetry = (state: string): boolean => ["failed", "not_started", "stopped"].includes(state);
/** The instruction that can be given once more. Not when the owner has gone on since. */
export function retryOf({ child, dispatches }: ChildPage): Dispatch | null {
  const last = dispatches.at(-1);
  return last && canRetry(last.state) && canRetry(child.state) ? last : null;
}
/** The instruction that waits for a free place. One behind a running turn stands in the session's own line. */
export const waitingOf = ({ dispatches }: ChildPage): Dispatch | null =>
  dispatches.findLast((d) => d.state === "waiting") ?? null;
