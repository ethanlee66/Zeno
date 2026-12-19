import { useMemo, useState, type ReactNode } from "react";
import { AlarmClock, Calendar as CalendarIcon, CalendarClock } from "lucide-react";
import { useT } from "../i18n";
import type { TodoItem } from "../types";
import { dueInputParts, dueState, formatAbsolute, formatWhen, localDateStr, snoozeInputValue, snoozePreset } from "../utils/todoMeta";
import { Button, Calendar, Collapsible, Popover, PopoverContent, PopoverTrigger, TimePicker, Tooltip } from "./ui";

const DUE_CLS = {
  overdue: "border border-rose-200/80 bg-rose-50 text-rose-700",
  soon: "border border-amber-200/80 bg-amber-50 text-amber-800",
  normal: "bg-stone-100 text-stone-500",
};

const SNOOZE_PRESETS = ["tonight", "tomorrow", "inTwoDays", "nextMonday"] as const;

export function DueBadge({ item }: { item: TodoItem }) {
  const tb = useT().todos.bits;
  const state = dueState(item);
  if (!item.due || !state) return null;
  const tip = tb.dueTip(formatAbsolute(item.due, item.due_has_time), state === "overdue");
  return (
    <Tooltip content={tip}>
      <span className={`inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-md px-2 py-0.5 text-xs font-medium leading-4 tabular-nums ${DUE_CLS[state]}`}>
        <CalendarIcon className="h-3 w-3 shrink-0" />
        {state === "overdue" && !item.done ? tb.overduePrefix : ""}{formatWhen(item.due, item.due_has_time)}
      </span>
    </Tooltip>
  );
}

interface TodoActionsMenuProps {
  item: TodoItem; busy?: boolean;
  onSetDue: (item: TodoItem, due: string | null) => void;
  onSetSnooze: (item: TodoItem, snooze: string | null) => void;
  variant?: "button" | "icon"; only?: "due" | "snooze"; label?: ReactNode;
}

export function TodoActionsMenu({ item, busy, onSetDue, onSetSnooze, variant = "button", only, label }: TodoActionsMenuProps) {
  const t = useT();
  const tb = t.todos.bits;
  const [open, setOpen] = useState(false);
  const [dueDate, setDueDate] = useState("");
  const [dueTime, setDueTime] = useState("");
  const [showDueTime, setShowDueTime] = useState(false);
  const [snoozeDate, setSnoozeDate] = useState("");
  const [snoozeTime, setSnoozeTime] = useState("09:00");
  const [showCustom, setShowCustom] = useState(false);

  const handleOpenChange = (next: boolean) => {
    if (next) {
      const parts = dueInputParts(item);
      setDueDate(parts.date); setDueTime(parts.time); setShowDueTime(Boolean(parts.time));
      const [sd, st] = snoozeInputValue(item).split("T");
      setSnoozeDate(sd || localDateStr(new Date())); setSnoozeTime((st || "09:00").slice(0, 5));
      setShowCustom(false);
    }
    setOpen(next);
  };

  const apply = (fn: () => void) => { setOpen(false); fn(); };
  const showTonight = useMemo(() => new Date().getHours() < 18, [open]);
  const triggerTip = only === "due" ? tb.setDueTime : only === "snooze" ? tb.snoozeReminder : tb.dueOrSnooze;

  return (
    <Popover open={open} onOpenChange={handleOpenChange}>
      <Tooltip content={triggerTip} disabled={open}>
        <PopoverTrigger asChild>
          {variant === "icon" ? (
            <Button variant="ghost" size="icon-sm" aria-label={triggerTip} disabled={busy} onClick={(e) => e.stopPropagation()} className="text-stone-500 hover:text-stone-900">
              {label ?? <CalendarClock className="h-3.5 w-3.5" />}
            </Button>
          ) : (
            <Button variant="secondary" size="sm" disabled={busy} onClick={(e) => e.stopPropagation()}>
              {label ?? (<><CalendarClock className="h-3.5 w-3.5" />{tb.dueSlashSnooze}</>)}
            </Button>
          )}
        </PopoverTrigger>
      </Tooltip>

      <PopoverContent align="end" onClick={(e) => e.stopPropagation()} className="max-h-[80vh] w-[272px] space-y-3 overflow-y-auto">
        {only !== "snooze" && (
          <div className="space-y-2">
            <div className="flex items-center justify-between text-xs font-semibold text-stone-600">
              <span className="inline-flex items-center gap-1.5"><CalendarClock className="h-3.5 w-3.5 text-stone-400" />{tb.setDue}</span>
              {dueDate && <span className="font-mono text-2xs font-medium text-stone-500">{dueDate}{dueTime ? ` ${dueTime}` : ""}</span>}
            </div>
            <Calendar value={dueDate} onChange={setDueDate} />
            <div>
              {!showDueTime && (
                <button type="button" onClick={() => setShowDueTime(true)} className="text-xs font-medium text-stone-500 transition hover:text-stone-900">
                  {tb.addTime}
                </button>
              )}
              <Collapsible open={showDueTime}>
                <div className="space-y-1 rounded-lg bg-stone-50 p-2">
                  <div className="flex items-center justify-between text-2xs font-medium text-stone-500">
                    <span>{tb.time}</span>
                    {!dueTime && <button type="button" onClick={() => setShowDueTime(false)} className="text-stone-400 hover:text-stone-700">{tb.collapse}</button>}
                  </div>
                  <TimePicker value={dueTime} onChange={setDueTime} optional />
                </div>
              </Collapsible>
            </div>
            <div className="flex items-center gap-1.5 pt-0.5">
              <Button variant="primary" size="xs" disabled={!dueDate} onClick={() => apply(() => onSetDue(item, dueTime ? `${dueDate}T${dueTime}` : dueDate))}>{t.common.save}</Button>
              {item.due && <Button variant="ghost" size="xs" onClick={() => apply(() => onSetDue(item, null))}>{tb.clearDue}</Button>}
            </div>
          </div>
        )}

        {only !== "due" && (
          <div className={`space-y-2 ${only ? "" : "border-t border-stone-100 pt-2.5"}`}>
            <div className="flex items-center gap-1.5 text-xs font-semibold text-stone-600"><AlarmClock className="h-3.5 w-3.5 text-stone-400" />{tb.snoozeUntil}</div>
            <div className="grid grid-cols-2 gap-1.5">
              {SNOOZE_PRESETS.filter((k) => showTonight || k !== "tonight").map((k) => (
                <Button key={k} variant="secondary" size="xs" onClick={() => apply(() => onSetSnooze(item, snoozePreset(k)))}>{tb.snoozePresets[k]}</Button>
              ))}
              <Button variant={showCustom ? "soft" : "secondary"} size="xs" className={showTonight ? "col-span-2" : ""} onClick={() => setShowCustom((v) => !v)}>
                {tb.custom}
              </Button>
            </div>
            <Collapsible open={showCustom}>
              <div className="space-y-2 rounded-lg border border-stone-200/80 bg-stone-50/70 p-2">
                <Calendar value={snoozeDate} onChange={setSnoozeDate} showPresets={false} />
                <TimePicker value={snoozeTime} onChange={setSnoozeTime} optional={false} />
                <div className="flex items-center justify-between pt-0.5">
                  <span className="font-mono text-2xs text-stone-500">{snoozeDate} {snoozeTime || "09:00"}</span>
                  <Button variant="primary" size="xs" disabled={!snoozeDate} onClick={() => apply(() => onSetSnooze(item, `${snoozeDate}T${snoozeTime || "09:00"}`))}>{tb.confirmSnooze}</Button>
                </div>
              </div>
            </Collapsible>
            {item.snooze && (
              <Button variant="ghost" size="xs" className="w-full justify-start text-stone-500" onClick={() => apply(() => onSetSnooze(item, null))}>
                {tb.cancelSnooze(formatWhen(item.snooze, true))}
              </Button>
            )}
          </div>
        )}
      </PopoverContent>
    </Popover>
  );
}
