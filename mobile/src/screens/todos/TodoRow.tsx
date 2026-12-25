import type { ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { t } from "../../i18n";
import { Spinner } from "../../Icons";
import type { TodoStore } from "../../logic/todoStore.ts";
import { plain } from "../../logic/todoText.ts";
import {
  COMPLETE,
  RESTORE,
  hasFailed,
  isClosed,
  isSnoozed,
  phaseOf,
  type Link,
  type Todo,
} from "../../logic/todos.ts";
import { animateLayout } from "../../motion";
import type { Desk } from "../../nav";
import { useTheme } from "../../theme";
import { Press, Txt, styles } from "../../ui";
import { WorkspaceTag } from "../home/WorkspaceTag";
import { Check, DueText, PriorityMark, SnoozeText } from "./parts";

/** Completes an open to-do or brings a closed one back, with a tick and a way to undo it. */
export function toggle(todos: TodoStore, todo: Todo, at: string): Promise<boolean> {
  native.haptic("tick");
  animateLayout();
  const closed = isClosed(todo);
  return todos.change(todo, closed ? RESTORE : COMPLETE, at, closed ? "restored" : "done");
}

function Meta({ desk, todo, link, now }: { desk: Desk; todo: Todo; link: Link | undefined; now: number }) {
  const { data } = desk.inbox;
  const failed = link && phaseOf(todo, link) === "finished" && hasFailed(link);
  return (
    <View style={styles.wrap}>
      <PriorityMark todo={todo} />
      {todo.isNew && !todo.done && (
        <Txt size="small" medium tone="brandInk">
          {t.todos.isNew}
        </Txt>
      )}
      {todo.rejected && (
        <Txt size="small" tone="inkMuted">
          {t.todos.rejected}
        </Txt>
      )}
      {todo.awaiting && (
        <Txt size="small" medium tone="brandInk">
          {t.todos.confirm}
        </Txt>
      )}
      {failed && (
        <Txt size="small" medium tone="danger">
          {t.todos.failed}
        </Txt>
      )}
      {isSnoozed(todo, now) && <SnoozeText todo={todo} now={now} />}
      <DueText todo={todo} now={now} />
      {data && <WorkspaceTag data={data} id={todo.domain} />}
    </View>
  );
}

export function TodoRow({
  desk,
  todo,
  link,
  now,
  at,
  selected,
  onOpen,
}: {
  desk: Desk;
  todo: Todo;
  link: Link | undefined;
  now: number;
  /** Where to say that it was completed. */
  at: string;
  selected: boolean;
  onOpen: () => void;
}): ReactNode {
  const c = useTheme();
  const text = plain(todo.shownText);
  const label = isClosed(todo) ? t.todos.restoreItem(text) : t.todos.completeItem(text);
  return (
    // Always with a background: one that comes later is drawn without the round corners.
    <View style={[local.row, { backgroundColor: selected ? c.card : c.shell }]}>
      {desk.canSend && (
        <Check checked={todo.done} label={label} onPress={() => void toggle(desk.todos, todo, at)} />
      )}
      <Press onPress={onOpen} selected={selected} style={styles.fill}>
        {(pressed) => (
          <View
            style={[
              styles.line,
              local.body,
              !desk.canSend && local.alone,
              pressed && { backgroundColor: c.pill },
            ]}
          >
            <View style={styles.itemBody}>
              <Txt lines={3} tone={todo.done ? "inkMuted" : "ink"}>
                {text || t.common.untitled}
              </Txt>
              <Meta desk={desk} todo={todo} link={link} now={now} />
            </View>
            {phaseOf(todo, link) === "running" && <Spinner />}
          </View>
        )}
      </Press>
    </View>
  );
}

const local = StyleSheet.create({
  row: { flexDirection: "row", borderRadius: 12, marginHorizontal: -8 },
  body: { minHeight: 48, paddingVertical: 11, paddingLeft: 2, paddingRight: 10, borderRadius: 12, gap: 12 },
  alone: { paddingLeft: 12 },
});
