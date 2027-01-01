/** What the home tab and the task history show: pinned, active, working, snoozed and settled items. */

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
  type Permission,
  type Snapshot,
} from "./model.ts";
import type { PinnedMap } from "./pinStore.ts";
import {
  allTodos,
  handoffsOf,
  handoffStamp,
  hasFailed,
  isSnoozed,
  todoKey,
  type Link,
  type Todo,
  type TodoData,
} from "./todos.ts";
import { moment } from "./todoTime.ts";

export interface HomeData {
  inbox: Snapshot;
  /** `null` until they are loaded. */
  todos: TodoData | null;
  /** What was put aside, by `todoKey` or `failureKey`. */
  dismissed: Readonly<Record<string, string>>;
  /** Locally pinned items on this phone, by stable pin key -> pinnedAt ms. */
  pinned?: PinnedMap;
}

/** A turn of Zeno that ended and needs the owner: on a to-do, or a failed task that has none. */
export type Handoff =
  | { kind: "todo"; key: string; todo: Todo; card: Card | null; failed: boolean; endedAt: number }
  | { kind: "task"; key: string; card: Card; failed: true; endedAt: number };

export type HomeTarget =
  | { kind: "permission"; id: string }
  | { kind: "card"; id: string }
  | { kind: "chat"; id: string }
  | { kind: "todo"; id: string; domain: string };

export const permissionPinKey = (id: string): string => `permission:${id}`;
export const cardPinKey = (id: string): string => `card:${id}`;
export const chatPinKey = (id: string): string => `chat:${id}`;
export const todoPinKey = (todo: Pick<Todo, "domain" | "id">): string => `todo:${todoKey(todo)}`;

export type ActiveItem =
  | {
      kind: "permission";
      key: string;
      pinKey: string;
      pinAliases: readonly string[];
      canPin: false;
      route: HomeTarget;
      permission: Permission;
      returnedAt: number;
    }
  | {
      kind: "plan";
      key: string;
      pinKey: string;
      pinAliases: readonly string[];
      canPin: true;
      route: HomeTarget;
      card: Card;
      returnedAt: number;
    }
  | {
      kind: "choice";
      key: string;
      pinKey: string;
      pinAliases: readonly string[];
      canPin: true;
      route: HomeTarget;
      topic: Topic;
      returnedAt: number;
    }
  | {
      kind: "handoff";
      key: string;
      pinKey: string;
      pinAliases: readonly string[];
      canPin: true;
      route: HomeTarget;
      handoff: Handoff;
      returnedAt: number;
    };

export type WorkingItem =
  | {
      kind: "workingChat";
      key: string;
      pinKey: string;
      pinAliases: readonly string[];
      canPin: true;
      route: HomeTarget;
      topic: Topic;
      activeAt: number;
    }
  | {
      kind: "workingCard";
      key: string;
      pinKey: string;
      pinAliases: readonly string[];
      canPin: true;
      route: HomeTarget;
      card: Card;
      activeAt: number;
    };

export type PinnableHomeItem = Exclude<ActiveItem, { kind: "permission" }> | WorkingItem;
export type PinnedItem = PinnableHomeItem & { pinnedAt: number };

export interface SnoozedItem {
  kind: "snoozed";
  key: string;
  route: HomeTarget;
  todo: Todo;
  wakeAt: number;
}

export type SettledItem =
  | {
      kind: "card";
      key: string;
      route: HomeTarget;
      card: Card;
      settledAt: number;
      dismissed: boolean;
    }
  | {
      kind: "todo";
      key: string;
      route: HomeTarget;
      todo: Todo;
      link: Link;
      failed: boolean;
      settledAt: number;
      dismissed: true;
    };

export interface HomeView {
  pinned: PinnedItem[];
  active: ActiveItem[];
  working: WorkingItem[];
  snoozed: SnoozedItem[];
  /** Preview slice of settled items (up to `SETTLED_PREVIEW_LIMIT`). */
  settled: SettledItem[];
  /** Total count of settled items before preview truncation. */
  settledTotal: number;
  hasHistory: boolean;
  /** How much waits for the owner (all active items, whether pinned or not). */
  waiting: number;
}

export const SETTLED_PREVIEW_LIMIT = 10;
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

export const targetOf = (item: Item): HomeTarget =>
  item.kind === "topic" ? { kind: "chat", id: item.id } : { kind: item.kind, id: item.id };
export const handoffTarget = (h: Handoff): HomeTarget =>
  h.kind === "todo" ? { kind: "todo", id: h.todo.id, domain: h.todo.domain } : { kind: "card", id: h.card.id };

const planReturnedAt = (card: Card): number => card.finishedAt || card.updatedAtMs || card.createdAt;
const workingCardAt = (card: Card): number => card.updatedAtMs || card.createdAt;
const cardPinAliases = (card: Card): readonly string[] =>
  card.todoId ? [todoPinKey({ domain: card.domain, id: card.todoId })] : [];

function pinnedAtOf(
  pinned: PinnedMap | undefined,
  primaryKey: string,
  aliasKeys: readonly string[] = [],
): number | null {
  if (!pinned) return null;
  let latest: number | null = null;
  for (const key of [primaryKey, ...aliasKeys]) {
    const at = pinned[key];
    if (typeof at === "number" && Number.isFinite(at) && at > 0 && (latest === null || at > latest)) {
      latest = at;
    }
  }
  return latest;
}

function compareActive(a: ActiveItem, b: ActiveItem): number {
  const aPerm = a.kind === "permission";
  const bPerm = b.kind === "permission";
  if (aPerm && bPerm) {
    return a.permission.deadline - b.permission.deadline || a.key.localeCompare(b.key);
  }
  if (aPerm !== bPerm) return aPerm ? -1 : 1;
  return b.returnedAt - a.returnedAt || a.key.localeCompare(b.key);
}

export function homeView({ inbox, todos, dismissed, pinned }: HomeData, now: number): HomeView {
  const decisions = waitingItems(inbox, now);
  const running = runningCards(inbox);
  const runningSet = new Set(running);
  const runningIds = new Set(running.map((c) => c.id));
  const topics = runningTopics(inbox, now);
  const finished = finishedCards(inbox);
  const cards = new Map(inbox.cards.map((c) => [c.id, c]));
  const planIds = new Set(
    decisions.filter((item): item is Extract<Item, { kind: "card" }> => item.kind === "card").map((i) => i.id),
  );

  const onTodos = (todos ? handoffsOf(todos, now, dismissed) : []).flatMap((todo): Handoff[] => {
    const link = todos?.links[todoKey(todo)];
    if (!link) return [];
    const card = cards.get(link.taskId) ?? null;
    // Listed above as a plan, or at work again since the to-dos were loaded.
    if (card && (isPlanReady(card) || runningSet.has(card))) return [];
    const endedAt = link.finishedAt || (card ? finishedTime(card) : 0);
    return [{ kind: "todo", key: todoKey(todo), todo, card, failed: hasFailed(link), endedAt }];
  });
  const alone = finished
    .filter((card) => isLoneFailure(card, now) && dismissed[failureKey(card)] !== failureStamp(card))
    .map((card): Handoff => ({
      kind: "task",
      key: failureKey(card),
      card,
      failed: true,
      endedAt: finishedTime(card),
    }));
  const handoffs = [...onTodos, ...alone];

  const activeCandidates: ActiveItem[] = [
    ...decisions.map((item): ActiveItem => {
      switch (item.kind) {
        case "permission": {
          const key = permissionPinKey(item.permission.id);
          return {
            kind: "permission",
            key,
            pinKey: key,
            pinAliases: [],
            canPin: false,
            route: targetOf(item),
            permission: item.permission,
            returnedAt: item.permission.deadline,
          };
        }
        case "card": {
          const key = cardPinKey(item.card.id);
          return {
            kind: "plan",
            key,
            pinKey: key,
            pinAliases: cardPinAliases(item.card),
            canPin: true,
            route: targetOf(item),
            card: item.card,
            returnedAt: planReturnedAt(item.card),
          };
        }
        case "topic": {
          const key = chatPinKey(item.topic.id);
          return {
            kind: "choice",
            key,
            pinKey: key,
            pinAliases: [],
            canPin: true,
            route: targetOf(item),
            topic: item.topic,
            returnedAt: item.topic.updatedAt,
          };
        }
      }
    }),
    ...handoffs.map((handoff): ActiveItem => {
      const key = handoff.kind === "todo" ? todoPinKey(handoff.todo) : cardPinKey(handoff.card.id);
      const pinAliases =
        handoff.kind === "todo" && todos?.links[handoff.key]?.taskId
          ? [cardPinKey(todos.links[handoff.key]!.taskId)]
          : [];
      return {
        kind: "handoff",
        key,
        pinKey: key,
        pinAliases,
        canPin: true,
        route: handoffTarget(handoff),
        handoff,
        returnedAt: handoff.endedAt,
      };
    }),
  ];

  const workingCandidates: WorkingItem[] = [
    ...topics.map((topic): WorkingItem => {
      const key = chatPinKey(topic.id);
      return {
        kind: "workingChat",
        key,
        pinKey: key,
        pinAliases: [],
        canPin: true,
        route: { kind: "chat", id: topic.id },
        topic,
        activeAt: topic.updatedAt,
      };
    }),
    ...running.map((card): WorkingItem => {
      const key = cardPinKey(card.id);
      return {
        kind: "workingCard",
        key,
        pinKey: key,
        pinAliases: cardPinAliases(card),
        canPin: true,
        route: { kind: "card", id: card.id },
        card,
        activeAt: workingCardAt(card),
      };
    }),
  ];

  const pinnedItems: PinnedItem[] = [];
  const active: ActiveItem[] = [];
  for (const item of activeCandidates) {
    if (item.canPin) {
      const at = pinnedAtOf(pinned, item.pinKey, item.pinAliases);
      if (at !== null) {
        pinnedItems.push({ ...item, pinnedAt: at });
        continue;
      }
    }
    active.push(item);
  }

  const working: WorkingItem[] = [];
  for (const item of workingCandidates) {
    const at = pinnedAtOf(pinned, item.pinKey, item.pinAliases);
    if (at !== null) {
      pinnedItems.push({ ...item, pinnedAt: at });
      continue;
    }
    working.push(item);
  }

  pinnedItems.sort((a, b) => b.pinnedAt - a.pinnedAt || a.key.localeCompare(b.key));
  active.sort(compareActive);
  working.sort((a, b) => b.activeAt - a.activeAt || a.key.localeCompare(b.key));

  const snoozed: SnoozedItem[] = todos
    ? allTodos(todos)
        .filter((todo) => !todo.done && !todo.rejected && isSnoozed(todo, now))
        .map((todo): SnoozedItem => ({
          kind: "snoozed",
          key: todoPinKey(todo),
          route: { kind: "todo", id: todo.id, domain: todo.domain },
          todo,
          wakeAt: moment(todo.snooze) ?? Number.MAX_SAFE_INTEGER,
        }))
        .sort((a, b) => a.wakeAt - b.wakeAt || a.key.localeCompare(b.key))
    : [];

  const shownHandoffs = new Set(handoffs.map((h) => h.key));
  const handedOver = (card: Card) =>
    shownHandoffs.has(card.todoId ? todoKey({ domain: card.domain, id: card.todoId }) : failureKey(card));

  const finishedCardIds = new Set<string>();
  const settledCards: SettledItem[] = finished
    .filter((card) => !handedOver(card))
    .map((card): SettledItem => {
      finishedCardIds.add(card.id);
      const todoDismissed = Boolean(
        card.todoId
          && todos?.links[todoKey({ domain: card.domain, id: card.todoId })]
          && todos.links[todoKey({ domain: card.domain, id: card.todoId })]!.taskId === card.id
          && dismissed[todoKey({ domain: card.domain, id: card.todoId })]
            === handoffStamp(todos.links[todoKey({ domain: card.domain, id: card.todoId })]!),
      );
      const loneDismissed = !card.todoId && dismissed[failureKey(card)] === failureStamp(card);
      return {
        kind: "card",
        key: cardPinKey(card.id),
        route: { kind: "card", id: card.id },
        card,
        settledAt: finishedTime(card),
        dismissed: todoDismissed || loneDismissed,
      };
    });

  // Fallback for locally dismissed to-do handoffs whose finished card is no longer in `inbox.cards`.
  const settledDismissedTodos: SettledItem[] = todos
    ? allTodos(todos).flatMap((todo): SettledItem[] => {
        if (todo.done || todo.rejected || isSnoozed(todo, now)) return [];
        const key = todoKey(todo);
        const link = todos.links[key];
        if (!link || dismissed[key] !== handoffStamp(link)) return [];
        if (link.taskId && (finishedCardIds.has(link.taskId) || runningIds.has(link.taskId) || planIds.has(link.taskId))) {
          return [];
        }
        return [{
          kind: "todo",
          key: todoPinKey(todo),
          route: { kind: "todo", id: todo.id, domain: todo.domain },
          todo,
          link,
          failed: hasFailed(link),
          settledAt: link.finishedAt,
          dismissed: true,
        }];
      })
    : [];

  const allSettled = [...settledCards, ...settledDismissedTodos].sort(
    (a, b) => b.settledAt - a.settledAt || a.key.localeCompare(b.key),
  );

  return {
    pinned: pinnedItems,
    active,
    working,
    snoozed,
    settled: allSettled.slice(0, SETTLED_PREVIEW_LIMIT),
    settledTotal: allSettled.length,
    hasHistory: finished.length > 0 || allSettled.length > 0,
    waiting: activeCandidates.length,
  };
}

function itemKeyToken(item: ActiveItem | WorkingItem): string {
  switch (item.kind) {
    case "permission":
    case "plan":
    case "choice":
    case "workingChat":
    case "workingCard":
      return `${item.kind}:${item.key}`;
    case "handoff":
      return `handoff:${item.key}:${item.handoff.failed}`;
  }
}

/** What the list shows, to tell a changed list from a refreshed one. */
export function homeKey(data: HomeData, now: number): string {
  const v = homeView(data, now);
  return [
    ...v.pinned.map((item) => `pin:${itemKeyToken(item)}`),
    "|",
    ...v.active.map(itemKeyToken),
    "|",
    ...v.working.map(itemKeyToken),
    "|",
    ...v.snoozed.map((item) => `snooze:${item.key}:${item.wakeAt}`),
    "|",
    ...v.settled.map((item) =>
      item.kind === "card"
        ? `settled:${item.key}:${cardOutcome(item.card)}:${item.dismissed}`
        : `settled:${item.key}:${item.failed}`,
    ),
    String(v.settledTotal),
  ].join(" ");
}

/** What to open beside the list, when there is room for both. */
export function defaultHomeTarget(data: HomeData, now: number): HomeTarget | null {
  const view = homeView(data, now);
  const urgentPermission = view.active.find((item) => item.kind === "permission");
  if (urgentPermission) return urgentPermission.route;
  if (view.pinned[0]) return view.pinned[0].route;
  if (view.active[0]) return view.active[0].route;
  if (view.working[0]) return view.working[0].route;
  if (view.snoozed[0]) return view.snoozed[0].route;
  return view.settled[0]?.route ?? null;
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
