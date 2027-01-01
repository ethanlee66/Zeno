/** Ask Zeno tab logic: main/parallel split, pinned & day grouping, time labels, default target, and dock status. */

import { MAIN, type Topic } from "./chat.ts";
import { isUnderway } from "./children.ts";

/** Bottom dock tabs in display order: Needs you, To-dos, Ask Zeno. */
export const HOME_TABS = ["waiting", "todos", "chat"] as const;
export type HomeTab = (typeof HOME_TABS)[number];

export const tabIndex = (tab: HomeTab): number => {
  const i = HOME_TABS.indexOf(tab);
  return i < 0 ? 0 : i;
};

export const tabAt = (index: number): HomeTab =>
  HOME_TABS[Math.max(0, Math.min(HOME_TABS.length - 1, Math.round(index)))] ?? "waiting";

export type DayGroup = "today" | "yesterday" | "week" | "earlier";
export type TopicGroup = "pinned" | DayGroup;
const GROUP_ORDER: readonly TopicGroup[] = ["pinned", "today", "yesterday", "week", "earlier"];

const EMPTY_MAIN: Topic = {
  id: MAIN,
  title: "",
  domain: "all",
  isMain: true,
  pinned: false,
  updatedAt: 0,
  activeAt: 0,
  running: false,
  pendingPermission: false,
  pendingQuestion: false,
  needsOwner: false,
  queueCount: 0,
  children: [],
};

/** Splits the server listing into the always-present main session and all parallel topics. */
export function splitTopics(topics: readonly Topic[] | null): { main: Topic; parallels: Topic[] } {
  const list = topics ?? [];
  const main = list.find((x) => x.isMain || x.id === MAIN) ?? EMPTY_MAIN;
  const parallels = list.filter((x) => !x.isMain && x.id !== MAIN);
  return { main, parallels };
}

/** Calendar days between `ms` and `now`; 0 for the future (clock skew), Infinity when missing/invalid. */
function daysAgo(ms: number, now: number): number {
  if (!Number.isFinite(ms) || ms <= 0) return Infinity;
  const d = new Date(ms);
  const n = new Date(now);
  if (Number.isNaN(d.getTime()) || Number.isNaN(n.getTime())) return Infinity;
  const day = (x: Date) => Date.UTC(x.getFullYear(), x.getMonth(), x.getDate());
  return Math.max(0, (day(n) - day(d)) / 86_400_000);
}

function dayGroup(ms: number, now: number): DayGroup {
  const days = daysAgo(ms, now);
  if (days === 0) return "today";
  if (days === 1) return "yesterday";
  return days < 7 ? "week" : "earlier";
}

/** Pinned topics first, then the rest by the day they were last active; order kept inside each group, empty groups omitted. */
export function groupTopics<T extends { activeAt: number; updatedAt?: number; pinned?: boolean }>(
  topics: readonly T[],
  now: number,
): { group: TopicGroup; items: T[] }[] {
  const groups: Record<TopicGroup, T[]> = { pinned: [], today: [], yesterday: [], week: [], earlier: [] };
  for (const topic of topics) {
    const at = topic.activeAt || topic.updatedAt || 0;
    groups[topic.pinned ? "pinned" : dayGroup(at, now)].push(topic);
  }
  return GROUP_ORDER.filter((group) => groups[group].length > 0).map((group) => ({ group, items: groups[group] }));
}

const pad = (n: number) => String(n).padStart(2, "0");

/** Compact timestamp aligned with web `rowTime`: HH:MM for today/yesterday, MM-DD within a year, YYYY older. */
export function formatTopicTime(ms: number, now: number, group?: TopicGroup): string {
  if (!Number.isFinite(ms) || ms <= 0) return "";
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return "";
  const days = daysAgo(ms, now);
  const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  if (days === 0 || group === "yesterday") return hm;
  return days < 365 ? `${pad(d.getMonth() + 1)}-${pad(d.getDate())}` : String(d.getFullYear());
}

export type AskRoute = { kind: "chat"; id: string; domain?: string } | { kind: "child"; id: string };

export const isAskRoute = (route: AskRoute | { kind: string } | null | undefined): route is AskRoute =>
  route?.kind === "chat" || route?.kind === "child";

/** Default detail target beside the Ask Zeno list on wide screens: keeps the last chosen thread/child, falling back to main. */
export function defaultTopicTarget(last: AskRoute | null, topics: readonly Topic[] | null): AskRoute {
  if (!last) return { kind: "chat", id: MAIN };
  if (last.kind === "child" && topics !== null) {
    const exists = topics.some((t) => t.children.some((c) => c.id === last.id));
    if (!exists) return { kind: "chat", id: MAIN };
  }
  return last;
}

/** Wide-screen auto-open target: only the Ask Zeno tab auto-opens a detail pane beside the list. */
export function wideAutoOpenRoute(
  wide: boolean,
  tab: HomeTab,
  lastChatRoute: AskRoute | null,
  topics: readonly Topic[] | null,
): AskRoute | null {
  if (!wide || tab !== "chat") return null;
  return defaultTopicTarget(lastChatRoute, topics);
}

/** True when the stack holds only the single route that was auto-opened by split view. */
export const isAutoOpenStack = (stackKeys: readonly string[], autoKey: string | null): boolean =>
  autoKey !== null && stackKeys.length === 1 && stackKeys[0] === autoKey;

/** Auto-opened panes stay beside the list even if Spread was remembered, until the user explicitly opens or expands. */
export const isSpreadFull = (
  page: "talk" | "todo" | null,
  spreads: Readonly<Record<"talk" | "todo", boolean>>,
  autoOpen: boolean,
): boolean => page !== null && !autoOpen && spreads[page];

export interface AskTabStatus {
  /** Topics awaiting permission/choice plus child topics awaiting owner input. */
  attention: number;
  /** Running topics plus underway child topics. */
  running: number;
  /** Completed/updated child topics not yet opened. */
  unseen: number;
}

/** Summarizes background activity across all topics and child topics for the bottom dock indicator. */
export function askTabStatus(topics: readonly Topic[] | null): AskTabStatus {
  let attention = 0;
  let running = 0;
  let unseen = 0;
  for (const topic of topics ?? []) {
    if (topic.needsOwner) attention++;
    if (topic.running) running++;
    for (const child of topic.children) {
      if (child.state === "needs_owner") attention++;
      else if (isUnderway(child.state)) running++;
      else if (child.unseen) unseen++;
    }
  }
  return { attention, running, unseen };
}
