// The editor's fields and how they map to a task.
import type { ChatEnginePref, DomainScope, ScheduledRepeat, ScheduledTask, ScheduledTaskPayload } from "../../types";
import { shiftDate, weekdayOf } from "./scheduleText";

/** What the owner picks; "every day" is a weekly repeat with all seven days. */
export type RepeatKind = "daily" | "weekly" | "monthly" | "interval" | "once";
export type IntervalUnit = "minutes" | "hours";

/** The fields of every kind are kept, so switching back and forth loses nothing. */
export interface ScheduleForm {
  prompt: string; title: string; domain: DomainScope; engine: ChatEnginePref | null;
  kind: RepeatKind; time: string; days: number[]; day: number; every: string; unit: IntervalUnit; date: string;
}
export type SchedulePreset = Partial<Pick<ScheduleForm, "prompt" | "kind" | "time" | "days" | "day">>;
export type ScheduleIssue = "days" | "interval" | "past";

const WEEK = [1, 2, 3, 4, 5, 6, 7];
export const WORKDAYS = [1, 2, 3, 4, 5];
const MIN_MINUTES = 5, MAX_MINUTES = 10_080;

/** `now`: wall clock of the home time zone. */
export const newForm = (now: string, preset: SchedulePreset = {}): ScheduleForm => ({
  prompt: "", title: "", domain: "all", engine: null,
  kind: "daily", time: "09:00", days: [weekdayOf(now)], day: 1, every: "1", unit: "hours", date: shiftDate(now, 1), ...preset,
});

export function formOf(task: ScheduledTask, now: string): ScheduleForm {
  const base = newForm(now, { prompt: task.prompt });
  const form = { ...base, title: task.title, domain: task.domain, engine: task.engine };
  const r = task.repeat;
  switch (r.kind) {
    case "once": return { ...form, kind: "once", date: r.at.slice(0, 10), time: r.at.slice(11, 16) };
    case "monthly": return { ...form, kind: "monthly", day: r.day, time: r.time };
    case "interval": return r.minutes % 60 === 0
      ? { ...form, kind: "interval", every: String(r.minutes / 60), unit: "hours" }
      : { ...form, kind: "interval", every: String(r.minutes), unit: "minutes" };
    case "weekly": return r.days.length === 7 ? { ...form, kind: "daily", time: r.time } : { ...form, kind: "weekly", days: r.days, time: r.time };
  }
}

export function repeatOf(form: ScheduleForm): ScheduledRepeat {
  switch (form.kind) {
    case "daily": return { kind: "weekly", days: WEEK, time: form.time };
    case "weekly": return { kind: "weekly", days: [...form.days].sort((a, b) => a - b), time: form.time };
    case "monthly": return { kind: "monthly", day: form.day, time: form.time };
    case "interval": return { kind: "interval", minutes: Number(form.every) * (form.unit === "hours" ? 60 : 1) };
    case "once": return { kind: "once", at: `${form.date}T${form.time}` };
  }
}

/** A one-off task whose time has passed. */
const isOver = (task: ScheduledTask, now: string) => task.repeat.kind === "once" && task.repeat.at <= now;

/** What is wrong with the time. A one-off task that is over may keep its time while its text is edited. */
export function issueOf(form: ScheduleForm, now: string, task: ScheduledTask | null): ScheduleIssue | null {
  const r = repeatOf(form);
  if (r.kind === "weekly") return r.days.length ? null : "days";
  if (r.kind === "interval") return Number.isInteger(r.minutes) && r.minutes >= MIN_MINUTES && r.minutes <= MAX_MINUTES ? null : "interval";
  if (r.kind !== "once" || r.at > now) return null;
  return task?.repeat.kind === "once" && task.repeat.at === r.at && !task.enabled ? null : "past";
}

/**
 * The save request. A one-off task with a new time is switched on: it switches itself off when it runs, perhaps after
 * this list was read. One that the owner switched off before its time stays off.
 */
export function payloadOf(form: ScheduleForm, now: string, task: ScheduledTask | null): ScheduledTaskPayload {
  const repeat = repeatOf(form);
  const sameTime = task?.repeat.kind === "once" && repeat.kind === "once" && repeat.at === task.repeat.at;
  const renewed = task?.repeat.kind === "once" && !sameTime && (task.enabled || isOver(task, now));
  return {
    ...(task ? { id: task.id } : {}), title: form.title.trim(), prompt: form.prompt.trim(), domain: form.domain, repeat, engine: form.engine,
    ...(renewed ? { enabled: true } : {}),
  };
}
