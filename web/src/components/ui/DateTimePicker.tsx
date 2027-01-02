import { useEffect, useMemo, useState } from "react";
import { ChevronLeft, ChevronRight, X } from "lucide-react";
import { cn } from "../../utils/cn";
import { useT } from "../../i18n";
import { localDateStr } from "../../utils/todoMeta";
import { Select, type SelectOption } from "./Select";

const TIME_PRESETS = ["09:00", "10:00", "12:00", "14:00", "18:00", "20:00"];
const HOURS = Array.from({ length: 24 }, (_, h) => String(h).padStart(2, "0"));
const MINUTES = Array.from({ length: 12 }, (_, i) => String(i * 5).padStart(2, "0"));
const PRESET_BTN = (active: boolean) =>
  cn("rounded-md border px-1.5 py-1 text-2xs font-medium transition",
    active ? "border-stone-900 bg-stone-900 text-white" : "border-stone-200 bg-white text-stone-600 hover:border-stone-300 hover:bg-stone-50 hover:text-stone-900");

function parseDateValue(val: string): Date | null {
  const m = val.match(/^(\d{4})-(\d{2})-(\d{2})$/);
  if (!m) return null;
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  return Number.isNaN(d.getTime()) ? null : d;
}
const addDays = (base: Date, days: number) => new Date(base.getFullYear(), base.getMonth(), base.getDate() + days);

export interface CalendarProps { value: string; onChange: (dateStr: string) => void; showPresets?: boolean; }

export function Calendar({ value, onChange, showPresets = true }: CalendarProps) {
  const t = useT();
  const todayStr = localDateStr(new Date());
  const [viewMonth, setViewMonth] = useState(() => {
    const b = parseDateValue(value) ?? new Date();
    return { year: b.getFullYear(), month: b.getMonth() };
  });

  useEffect(() => {
    const d = parseDateValue(value);
    if (d) setViewMonth({ year: d.getFullYear(), month: d.getMonth() });
  }, [value]);

  const cells = useMemo(() => {
    const first = new Date(viewMonth.year, viewMonth.month, 1);
    const start = new Date(viewMonth.year, viewMonth.month, 1 - ((first.getDay() + 6) % 7));
    return Array.from({ length: 42 }, (_, i) => {
      const d = addDays(start, i);
      return { dateStr: localDateStr(d), day: d.getDate(), inMonth: d.getMonth() === viewMonth.month };
    });
  }, [viewMonth]);

  const shiftMonth = (delta: number) =>
    setViewMonth((cur) => { const d = new Date(cur.year, cur.month + delta, 1); return { year: d.getFullYear(), month: d.getMonth() }; });

  const presets = useMemo(() => {
    const now = new Date(), day = now.getDay();
    return [
      { label: t.common.date.today, dateStr: localDateStr(now) },
      { label: t.common.date.tomorrow, dateStr: localDateStr(addDays(now, 1)) },
      { label: t.common.date.thisFriday, dateStr: localDateStr(addDays(now, day <= 5 ? 5 - day : 12 - day)) },
      { label: t.common.date.nextMonday, dateStr: localDateStr(addDays(now, (8 - day) % 7 || 7)) },
    ];
  }, [t]);

  return (
    <div className="space-y-2">
      {showPresets && (
        <div className="grid grid-cols-4 gap-1">
          {presets.map((p) => (
            <button key={p.label} type="button" onClick={() => onChange(p.dateStr)} className={PRESET_BTN(value === p.dateStr)}>{p.label}</button>
          ))}
        </div>
      )}
      <div className="flex items-center justify-between px-0.5">
        <button type="button" onClick={() => shiftMonth(-1)} aria-label={t.common.date.prevMonth} className="flex h-6 w-6 items-center justify-center rounded-md text-stone-500 transition hover:bg-stone-100 hover:text-stone-900">
          <ChevronLeft className="h-3.5 w-3.5" />
        </button>
        <span className="text-xs font-semibold text-stone-800">{t.common.date.monthTitle(viewMonth.year, viewMonth.month)}</span>
        <button type="button" onClick={() => shiftMonth(1)} aria-label={t.common.date.nextMonth} className="flex h-6 w-6 items-center justify-center rounded-md text-stone-500 transition hover:bg-stone-100 hover:text-stone-900">
          <ChevronRight className="h-3.5 w-3.5" />
        </button>
      </div>
      <div className="grid grid-cols-7 gap-0.5 text-center">
        {t.common.date.weekdays.map((w) => <div key={w} className="py-0.5 text-2xs font-medium text-stone-400">{w}</div>)}
        {cells.map((c) => {
          const isSelected = value === c.dateStr, isToday = todayStr === c.dateStr;
          return (
            <button
              key={c.dateStr} type="button" onClick={() => onChange(c.dateStr)}
              className={cn(
                "flex h-7 w-full items-center justify-center rounded-md text-xs tabular-nums transition",
                isSelected ? "bg-stone-900 font-semibold text-white"
                  : isToday ? "border border-stone-300 bg-stone-100 font-semibold text-stone-900 hover:bg-stone-200"
                    : c.inMonth ? "text-stone-700 hover:bg-stone-100" : "text-stone-300 hover:bg-stone-50 hover:text-stone-500",
              )}
            >
              {c.day}
            </button>
          );
        })}
      </div>
    </div>
  );
}

export interface TimePickerProps { value: string; onChange: (hhmm: string) => void; optional?: boolean; }

export function TimePicker({ value, onChange, optional = true }: TimePickerProps) {
  const t = useT();
  const hourOptions = useMemo<SelectOption[]>(() => HOURS.map((s) => ({ value: s, label: t.common.date.hourOption(s) })), [t]);
  const [, hh, mm] = value.match(/^(\d{2}):(\d{2})$/) ?? ["", "09", "00"];
  // A time set elsewhere (in a chat) may lie between the steps: it is offered as well, so it shows and stays.
  const minuteOptions = useMemo<SelectOption[]>(
    () => (MINUTES.includes(mm) ? MINUTES : [...MINUTES, mm].sort()).map((s) => ({ value: s, label: t.common.date.minuteOption(s) })),
    [t, mm],
  );

  return (
    <div className="space-y-1.5">
      <div className="grid grid-cols-3 gap-1">
        {TIME_PRESETS.map((p) => (
          <button key={p} type="button" onClick={() => onChange(p)} className={cn("font-mono", PRESET_BTN(value === p))}>{p}</button>
        ))}
      </div>
      <div className="flex items-center gap-1.5">
        <Select value={value ? hh : "09"} onValueChange={(h) => onChange(`${h}:${mm}`)} options={hourOptions} aria-label={t.common.date.hour} triggerClassName="flex-1" />
        <span className="text-xs text-stone-400">:</span>
        <Select value={value ? mm : "00"} onValueChange={(m) => onChange(`${hh}:${m}`)} options={minuteOptions} aria-label={t.common.date.minute} triggerClassName="flex-1" />
        {optional && value && (
          <button type="button" onClick={() => onChange("")} aria-label={t.common.date.clearTime} className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-stone-200 text-stone-400 transition hover:bg-stone-100 hover:text-stone-700">
            <X className="h-3.5 w-3.5" />
          </button>
        )}
      </div>
    </div>
  );
}
