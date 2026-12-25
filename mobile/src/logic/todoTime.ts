/** Due and snooze times. The computer writes them in its own local time; the phone shows that same clock. */

const DAY_MS = 86_400_000;
const pad = (n: number) => String(n).padStart(2, "0");
/** `2026-12-24`, optionally with `T18:00` and whatever follows. */
const WALL = /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}:\d{2}))?/;

export const dayOf = (d: Date): string => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;

/** The day and time as written, or `null` for anything that is not a date. */
export function wall(value: string | null): { day: string; time: string } | null {
  const m = WALL.exec(value ?? "");
  if (!m) return null;
  const day = `${m[1]}-${m[2]}-${m[3]}`;
  return startOf(day) === null ? null : { day, time: m[4] ?? "" };
}

/** Local midnight of a day; `null` when there is no such day. */
export function startOf(day: string): number | null {
  const [y = 0, m = 0, d = 0] = day.split("-").map(Number);
  const date = new Date(y, m - 1, d);
  return dayOf(date) === day ? date.getTime() : null;
}

export function moment(value: string | null): number | null {
  const w = wall(value);
  if (!w || !value) return null;
  if (!w.time) return startOf(w.day);
  const at = Date.parse(value.replace(" ", "T"));
  return Number.isNaN(at) ? null : at;
}

export function addDays(day: string, n: number): string {
  const [y = 0, m = 0, d = 0] = day.split("-").map(Number);
  return dayOf(new Date(y, m - 1, d + n));
}

/** Whole days from today, whatever the clock says and also where a day has 23 hours. */
export const daysUntil = (day: string, now: number): number =>
  Math.round(((startOf(day) ?? now) - (startOf(dayOf(new Date(now))) ?? now)) / DAY_MS);

/** What a sentence about a moment needs. `year`: only when it is not this one. `weekday`: 0 is Sunday. */
export interface When {
  days: number;
  year: number | null;
  month: number;
  date: number;
  weekday: number;
  time: string;
}
export function whenOf(value: string | null, hasTime: boolean, now: number): When | null {
  const w = wall(value);
  const start = w && startOf(w.day);
  if (!w || start === null) return null;
  const d = new Date(start);
  return {
    days: daysUntil(w.day, now),
    year: d.getFullYear() === new Date(now).getFullYear() ? null : d.getFullYear(),
    month: d.getMonth() + 1,
    date: d.getDate(),
    weekday: d.getDay(),
    time: hasTime ? w.time : "",
  };
}

export type Preset = "today" | "tonight" | "tomorrow" | "inTwoDays" | "nextMonday";
export interface Choice {
  id: Preset;
  value: string;
}
const nextMonday = (now: Date): number => (8 - now.getDay()) % 7 || 7;
/** Later ones that fall on the same day as an earlier one are left out. */
const distinct = (choices: Choice[]): Choice[] =>
  choices.filter((c, i) => choices.findIndex((x) => x.value === c.value) === i);

export function dueChoices(now: number): Choice[] {
  const today = dayOf(new Date(now));
  return distinct([
    { id: "today", value: today },
    { id: "tomorrow", value: addDays(today, 1) },
    { id: "inTwoDays", value: addDays(today, 2) },
    { id: "nextMonday", value: addDays(today, nextMonday(new Date(now))) },
  ]);
}

const MORNING = "09:00";
export const morningOf = (day: string): string => `${day}T${MORNING}`;
/** The console's presets; "tonight" is gone once it is 18:00. */
export function snoozeChoices(now: number): Choice[] {
  const d = new Date(now);
  const today = dayOf(d);
  const later = distinct([
    { id: "tomorrow", value: morningOf(addDays(today, 1)) },
    { id: "inTwoDays", value: morningOf(addDays(today, 2)) },
    { id: "nextMonday", value: morningOf(addDays(today, nextMonday(d))) },
  ]);
  return d.getHours() < 18 ? [{ id: "tonight", value: `${today}T18:00` }, ...later] : later;
}

/** Another day for a to-do that was due at a certain time keeps that time, unless it is over already. */
export function onDay(day: string, due: string | null, hasTime: boolean, now: number): string {
  const time = hasTime ? wall(due)?.time : "";
  const value = time ? `${day}T${time}` : day;
  return time && (moment(value) ?? 0) <= now ? day : value;
}

/** Whole weeks from this Monday on. */
export function dayGrid(now: number, weeks: number): string[][] {
  const d = new Date(now);
  const monday = addDays(dayOf(d), -((d.getDay() + 6) % 7));
  return Array.from({ length: weeks }, (_, w) =>
    Array.from({ length: 7 }, (_, i) => addDays(monday, w * 7 + i)),
  );
}
