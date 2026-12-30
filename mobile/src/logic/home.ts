/** What the home tab and the task history show: what waits for the owner, what runs and what has ended. */

import type { Topic } from "./chat.ts";
import {
  cardOutcome,
  finishedCards,
  finishedTime,
  isFinishedCard,
  isPlanReady,
  runningCards,
  runningTopics,
  waitingItems,
  type Card,
  type CardOutcome,
  type Item,
  type Snapshot,
} from "./model.ts";
import { handoffsOf, hasFailed, todoKey, type Todo, type TodoData } from "./todos.ts";

export interface HomeData {
  inbox: Snapshot;
  /** `null` until they are loaded. */
  todos: TodoData | null;
  /** What was put aside, by `todoKey` or `failureKey`. */
  dismissed: Readonly<Record<string, string>>;
}
/** A turn of Zeno that ended and needs the owner: on a to-do, or a failed task that has none. */
export type Handoff =
  | { kind: "todo"; key: string; todo: Todo; card: Card | null; failed: boolean; endedAt: number }
  | { kind: "task"; key: string; card: Card; failed: true; endedAt: number };
export interface HomeView {
  /** Zeno can't go on without an answer. */
  decisions: Item[];
  handoffs: Handoff[];
  topics: Topic[];
  running: Card[];
  /** The newest that ended, without those handed over. */
  recent: Card[];
  hasHistory: boolean;
  /** How much waits for the owner. */
  waiting: number;
}

export const RECENT_LIMIT = 3;
/** An older failure is history, so a phone that never opened it is not flooded. */
const FAILURE_MS = 7 * 86_400_000;

/** No to-do has an empty workspace, so this is never a `todoKey`. */
export const failureKey = (card: Card): string => `:${card.id}`;
/** Another failure of the same task counts again. */
export const failureStamp = (card: Card): string => String(finishedTime(card));
/** A failed task without a to-do: nothing else brings it up. */
export const isLoneFailure = (card: Card, now: number): boolean =>
  !card.todoId
  && isFinishedCard(card)
  && cardOutcome(card) === "failed"
  && now - finishedTime(card) < FAILURE_MS;

export function homeView({ inbox, todos, dismissed }: HomeData, now: number): HomeView {
  const decisions = waitingItems(inbox, now);
  const running = runningCards(inbox);
  const topics = runningTopics(inbox, now);
  const finished = finishedCards(inbox);
  const cards = new Map(inbox.cards.map((c) => [c.id, c]));

  const onTodos = (todos ? handoffsOf(todos, now, dismissed) : []).flatMap((todo): Handoff[] => {
    const link = todos?.links[todoKey(todo)];
    if (!link) return [];
    const card = cards.get(link.taskId) ?? null;
    // Listed above as a plan, or at work again since the to-dos were loaded.
    if (card && (isPlanReady(card) || running.includes(card))) return [];
    const endedAt = link.finishedAt || (card ? finishedTime(card) : 0);
    return [{ kind: "todo", key: todoKey(todo), todo, card, failed: hasFailed(link), endedAt }];
  });
  const alone = finished
    .filter((card) => isLoneFailure(card, now) && dismissed[failureKey(card)] !== failureStamp(card))
    .map((card): Handoff => ({ kind: "task", key: failureKey(card), card, failed: true, endedAt: finishedTime(card) }));
  const handoffs = [...onTodos, ...alone].sort((a, b) => b.endedAt - a.endedAt);

  const shown = new Set(handoffs.map((h) => h.key));
  const handedOver = (card: Card) =>
    shown.has(card.todoId ? todoKey({ domain: card.domain, id: card.todoId }) : failureKey(card));
  return {
    decisions,
    handoffs,
    topics,
    running,
    recent: finished.filter((card) => !handedOver(card)).slice(0, RECENT_LIMIT),
    hasHistory: finished.length > 0,
    waiting: decisions.length + handoffs.length,
  };
}

/** What the list shows, to tell a changed list from a refreshed one. */
export function homeKey(data: HomeData, now: number): string {
  const v = homeView(data, now);
  return [
    ...v.decisions.map((i) => `${i.kind}:${i.id}`),
    "|",
    ...v.handoffs.map((h) => `${h.key}:${h.failed}`),
    "|",
    ...v.topics.map((topic) => `chat:${topic.id}`),
    ...v.running.map((c) => c.id),
    "|",
    ...v.recent.map((c) => `${c.id}:${cardOutcome(c)}`),
  ].join(" ");
}

export type HomeTarget =
  | { kind: "permission"; id: string }
  | { kind: "card"; id: string }
  | { kind: "chat"; id: string }
  | { kind: "todo"; id: string; domain: string };
export const targetOf = (item: Item): HomeTarget =>
  item.kind === "topic" ? { kind: "chat", id: item.id } : { kind: item.kind, id: item.id };
export const handoffTarget = (h: Handoff): HomeTarget =>
  h.kind === "todo" ? { kind: "todo", id: h.todo.id, domain: h.todo.domain } : { kind: "card", id: h.card.id };

/** What to open beside the list, when there is room for both. */
export function defaultHomeTarget(data: HomeData, now: number): HomeTarget | null {
  const view = homeView(data, now);
  const [decision] = view.decisions;
  if (decision) return targetOf(decision);
  const [handoff] = view.handoffs;
  if (handoff) return handoffTarget(handoff);
  const [running] = view.running;
  if (running) return { kind: "card", id: running.id };
  const [topic] = view.topics;
  if (topic) return { kind: "chat", id: topic.id };
  const [recent] = view.recent;
  return recent ? { kind: "card", id: recent.id } : null;
}

export interface HistoryFilter {
  status: "all" | CardOutcome;
  domain: string | null;
  standalone: boolean;
}
/** The tasks a filter leaves. Every count says what choosing that filter would show, with the others as they are. */
export function historyOf(finished: Card[], { status, domain, standalone }: HistoryFilter) {
  const inDomain = finished.filter((c) => domain === null || c.domain === domain);
  const hasStatus = (c: Card) => status === "all" || cardOutcome(c) === status;
  const listed = standalone ? inDomain.filter((c) => !c.todoId) : inDomain;
  const counts = { all: listed.length, completed: 0, failed: 0, cancelled: 0 };
  for (const card of listed) counts[cardOutcome(card)]++;
  return {
    shown: listed.filter(hasStatus),
    counts,
    standalone: inDomain.filter((c) => !c.todoId && hasStatus(c)).length,
  };
}
