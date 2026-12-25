import { useEffect, useRef, type ReactNode } from "react";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { t } from "../../i18n";
import type { Said, TodoStore } from "../../logic/todoStore.ts";
import { isSnoozed, type Change, type Todo } from "../../logic/todos.ts";
import { addDays, dayOf, dueChoices, morningOf, onDay, snoozeChoices, wall } from "../../logic/todoTime.ts";
import { Sheet } from "../../Sheet";
import { WhenPicker } from "./WhenPicker";

export interface Asked {
  what: "due" | "snooze";
  todo: Todo;
}

/** Another date for a to-do, or putting it off. */
export function WhenSheet({
  asked,
  todos,
  now,
  at,
  onClose,
}: {
  asked: Asked | null;
  todos: TodoStore;
  now: number;
  /** Where to say how it went. */
  at: string;
  onClose: () => void;
}): ReactNode {
  // Stays readable while the sheet leaves.
  const last = useRef(asked);
  useEffect(() => {
    if (asked) last.current = asked;
  });
  const shown = asked ?? last.current;
  if (!shown) return null;
  const { todo, what } = shown;
  const today = dayOf(new Date(now));
  const apply = (change: Change, said: Said) => {
    native.haptic("tick");
    onClose();
    void todos.change(todo, change, at, said);
  };
  const setDue = (due: string | null) => apply({ due }, "due");
  const setSnooze = (snooze: string | null) => apply({ snooze }, snooze ? "snoozed" : "awake");
  const due = wall(todo.due);
  const snoozed = isSnoozed(todo, now);
  return (
    <Sheet open={asked !== null} onClose={onClose} title={what === "due" ? t.todos.reschedule : t.todos.later}>
      {what === "due" ? (
        <WhenPicker
          now={now}
          choices={dueChoices(now)}
          value={due && (todo.dueHasTime && due.time ? `${due.day}T${due.time}` : due.day)}
          first={today}
          clear={todo.due ? t.todos.clearDue : null}
          onPick={(v) => setDue(v && onDay(v, todo.due, todo.dueHasTime, now))}
          onDay={(day) => setDue(onDay(day, todo.due, todo.dueHasTime, now))}
          grid
        />
      ) : (
        <WhenPicker
          now={now}
          choices={snoozeChoices(now)}
          value={snoozed ? (todo.snooze?.slice(0, 16) ?? null) : null}
          first={addDays(today, 1)}
          clear={snoozed ? t.todos.clearSnooze : null}
          onPick={setSnooze}
          onDay={(day) => setSnooze(morningOf(day))}
          grid
        />
      )}
    </Sheet>
  );
}
