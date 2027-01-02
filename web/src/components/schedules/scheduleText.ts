// Scheduled tasks in words. Every time here is a wall clock of the home time zone ("2027-01-03T09:00"), never the browser's.
import { tr } from "../../i18n";
import type { ScheduledRepeat, ScheduledRun } from "../../types";

const DAY_MS = 86_400_000;
const WORKDAYS = "1,2,3,4,5";

/** The wall clock written in an RFC3339 time, to the minute. */
export const wallClock = (rfc3339: string): string => rfc3339.slice(0, 16);

/** The wall clock of a moment in the zone with this UTC offset ("+08:00"); in the browser's zone when it is unknown. */
export function wallAt(offset: string | null, at: Date): string {
  const m = offset?.match(/^([+-])(\d{2}):(\d{2})/);
  const minutes = m ? (m[1] === "-" ? -1 : 1) * (Number(m[2]) * 60 + Number(m[3])) : -at.getTimezoneOffset();
  return wallClock(new Date(at.getTime() + minutes * 60_000).toISOString());
}

/** The date `days` after the one of a wall clock. */
export const shiftDate = (wall: string, days: number): string =>
  new Date(Date.parse(wall.slice(0, 10)) + days * DAY_MS).toISOString().slice(0, 10);

/** ISO weekday of a wall clock, 1 = Monday. */
export const weekdayOf = (wall: string): number => new Date(Date.parse(wall.slice(0, 10))).getUTCDay() || 7;

/** "1月3日 09:00"; the year only when it is not the current one. */
export function dateText(wall: string, now: string): string {
  const [year, month, day] = wall.slice(0, 10).split("-").map(Number);
  return `${tr().schedules.date(wall.slice(0, 4) === now.slice(0, 4) ? null : year, month, day)} ${wall.slice(11, 16)}`;
}

/** "今天 18:00" / "明天 09:00", further away the date. */
export function whenText(wall: string, now: string): string {
  const day = tr().schedules.day;
  const diff = Math.round((Date.parse(wall.slice(0, 10)) - Date.parse(now.slice(0, 10))) / DAY_MS);
  const word = diff === 0 ? day.today : diff === 1 ? day.tomorrow : diff === -1 ? day.yesterday : null;
  return word ? `${word} ${wall.slice(11, 16)}` : dateText(wall, now);
}

export function repeatText(repeat: ScheduledRepeat, now: string): string {
  const t = tr().schedules.repeat;
  switch (repeat.kind) {
    case "once": return dateText(repeat.at, now);
    case "monthly": return t.monthly(repeat.day, repeat.time);
    case "interval": return repeat.minutes % 60 === 0 ? t.hours(repeat.minutes / 60) : t.minutes(repeat.minutes);
    case "weekly": {
      const days = [...repeat.days].sort((a, b) => a - b);
      if (days.length === 7) return t.daily(repeat.time);
      return days.join() === WORKDAYS ? t.workdays(repeat.time) : t.weekly(days, repeat.time);
    }
  }
}

/**
 * How the last run went; null while it runs (the row shows that itself). Its times are written in the zone of the
 * server, so they are moved to the home one.
 */
export function runText(run: ScheduledRun, now: string, offset: string | null): string | null {
  const t = tr().schedules;
  const when = whenText(wallAt(offset, new Date(run.finished_at ?? run.started_at)), now);
  return run.state === "running" ? null : t[run.state](when);
}
