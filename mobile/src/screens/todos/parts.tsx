import { useMemo, useState, type ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { t } from "../../i18n";
import { Icon } from "../../Icons";
import type { TodoStore } from "../../logic/todoStore.ts";
import { pieces, plain } from "../../logic/todoText.ts";
import { dueState, type Link as TaskLink, type Todo } from "../../logic/todos.ts";
import { whenOf } from "../../logic/todoTime.ts";
import { animateLayout } from "../../motion";
import { Pieces } from "../../Rich";
import { useTheme } from "../../theme";
import { Link, Note, Txt, styles } from "../../ui";
import { useTodoState } from "../../useTodos";

/** A text of a to-do, without Zeno's own marks. */
export function Rich({ text, bold, soft }: { text: string; bold?: boolean; soft?: boolean }): ReactNode {
  const parts = useMemo(() => pieces(text), [text]);
  return (
    <Txt size={bold ? "title" : "body"} bold={bold} tone={soft ? "inkSoft" : "ink"} selectable style={bold && local.title}>
      <Pieces pieces={parts} />
    </Txt>
  );
}

/** The date in words; a missed one says so and is not only coloured. */
export function DueText({ todo, now }: { todo: Todo; now: number }): ReactNode {
  const when = whenOf(todo.due, todo.dueHasTime, now);
  const state = dueState(todo, now);
  if (!when || todo.done) return null;
  const label = t.todos.when(when);
  if (state === "overdue") {
    return (
      <Txt size="small" medium tone="danger" style={styles.digits}>
        {t.todos.overdue(label)}
      </Txt>
    );
  }
  return (
    <Txt size="small" tone={state === "later" ? "inkMuted" : "amber"} style={styles.digits}>
      {t.todos.due(label)}
    </Txt>
  );
}
export function SnoozeText({ todo, now }: { todo: Todo; now: number }): ReactNode {
  const when = whenOf(todo.snooze, true, now);
  return (
    <Txt size="small" tone="inkMuted" style={styles.digits}>
      {when ? t.todos.until(t.todos.when(when)) : t.todos.snoozed}
    </Txt>
  );
}
export function PriorityMark({ todo }: { todo: Todo }): ReactNode {
  if (todo.priority !== "P0" && todo.priority !== "P1") return null;
  return (
    <Txt size="small" bold tone={todo.priority === "P0" ? "danger" : "amber"}>
      {todo.priority}
    </Txt>
  );
}

/** The state of the task on a to-do, from what the to-do list knows. */
export function taskState(link: TaskLink): string {
  const session = (t.state.session as Record<string, string>)[link.session];
  if (session) return session;
  if (link.status === "pending_approval") return t.state.pending;
  const { executing, executed, failed, rejected, expired } = t.state;
  const known: Record<string, string> = { executing, executed, failed, rejected, expired };
  return known[link.status] ?? t.state.unknown;
}

const useNotice = (todos: TodoStore, at: string) => {
  const { notice } = useTodoState(todos);
  return notice?.at === at ? notice : null;
};
/** What the last action at this place led to; `null` when there is nothing to say, so a footer can give way. */
export function useNoticeLine(todos: TodoStore, at: string): ReactNode {
  const notice = useNotice(todos, at);
  if (!notice) return null;
  const { failure, said, undo } = notice;
  if (failure) {
    const text = t.todos.problem[failure.problem];
    return (
      <Note tone="amber" action={<Link label={t.todos.dismiss} onPress={() => todos.dismiss(notice)} />}>
        {failure.detail ? `${text}\n${failure.detail}` : text}
      </Note>
    );
  }
  if (!said) return null;
  const take = () => {
    animateLayout();
    undo?.();
  };
  return (
    <Note action={undo && <Link label={t.todos.undo} onPress={take} />}>
      <Txt lines={2} tone="inkSoft">{`${t.todos.said[said]} · ${plain(notice.text)}`}</Txt>
    </Note>
  );
}

/** Completes or restores; its touch area is larger than the circle. */
export function Check({
  checked,
  label,
  onPress,
}: {
  checked: boolean;
  label: string;
  onPress: () => void;
}): ReactNode {
  const c = useTheme();
  return (
    <Pressable
      accessibilityRole="checkbox"
      accessibilityState={{ checked }}
      accessibilityLabel={label}
      onPress={onPress}
      style={local.check}
    >
      {({ pressed }) => (
        <View
          style={[
            local.circle,
            { borderColor: checked ? c.brand : c.strong },
            checked && { backgroundColor: c.brand },
            pressed && !checked && { backgroundColor: c.brandTint, borderColor: c.brand },
          ]}
        >
          {(checked || pressed) && <Icon name="check" size={14} color={checked ? c.onBrand : c.brand} />}
        </View>
      )}
    </Pressable>
  );
}

const PAGE = 40;
/** Hundreds of rows at once would make the phone stutter. */
export function useLimit(): { limit: number; more: () => void } {
  const [limit, setLimit] = useState(PAGE);
  return { limit, more: () => setLimit((n) => n + PAGE) };
}

const local = StyleSheet.create({
  title: { fontSize: 20, lineHeight: 28 },
  check: { width: 44, minHeight: 48, alignItems: "center", paddingTop: 13 },
  circle: { width: 22, height: 22, borderRadius: 11, borderWidth: 1.6, alignItems: "center", justifyContent: "center" },
});
