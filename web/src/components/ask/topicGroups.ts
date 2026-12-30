import { formatStamp } from "../../utils/common";

type DayGroup = "today" | "yesterday" | "week" | "earlier";
export type TopicGroup = "pinned" | DayGroup;
const ORDER: readonly TopicGroup[] = ["pinned", "today", "yesterday", "week", "earlier"];

/** Rows made up in the console, for a chat not listed yet, have no `active_at`. */
export const activeAt = (topic: { updated_at: string; active_at?: string }): string => topic.active_at ?? topic.updated_at;

/** Calendar days between `ts` and `now`; 0 for the future (clock differences), Infinity when unparsable. */
function daysAgo(ts: string, now: Date): number {
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return Infinity;
  const day = (x: Date) => Date.UTC(x.getFullYear(), x.getMonth(), x.getDate());
  return Math.max(0, (day(now) - day(d)) / 86_400_000);
}

function dayGroup(ts: string, now: Date): DayGroup {
  const days = daysAgo(ts, now);
  if (days === 0) return "today";
  if (days === 1) return "yesterday";
  return days < 7 ? "week" : "earlier";
}

/** Pinned topics, then the others by the day they were last active; order kept inside a group, empty groups left out. */
export function groupTopics<T extends { updated_at: string; active_at?: string; pinned?: boolean }>(topics: T[], now: Date): { group: TopicGroup; items: T[] }[] {
  const groups: Record<TopicGroup, T[]> = { pinned: [], today: [], yesterday: [], week: [], earlier: [] };
  for (const topic of topics) groups[topic.pinned ? "pinned" : dayGroup(activeAt(topic), now)].push(topic);
  return ORDER.filter((group) => groups[group].length > 0).map((group) => ({ group, items: groups[group] }));
}

/**
 * Today's topics show the time, older ones the date. Under "Yesterday" the group names the day, so the time says more.
 * Never more than five characters, as the column has one width: month and day for a year back, then the year alone.
 */
export function rowTime(ts: string, now: Date, group?: TopicGroup): string {
  const days = daysAgo(ts, now), stamp = formatStamp(ts, now);
  if (days === 0) return stamp;
  const [date, time] = stamp.split(" ");
  if (!date) return "";
  if (group === "yesterday") return time;
  return days < 365 ? date.slice(-5) : date.slice(0, 4);
}
