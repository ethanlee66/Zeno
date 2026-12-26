import { memo, useEffect, useRef, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { t } from "../../i18n";
import { Spinner } from "../../Icons";
import type { Snapshot } from "../../logic/model.ts";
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
  type MergeHint,
  type Todo,
} from "../../logic/todos.ts";
import { SwipeRow, type RowSwipe } from "../../SwipeRow";
import { useTheme } from "../../theme";
import { Press, RADIUS, Txt, styles } from "../../ui";
import { WorkspaceTag } from "../home/WorkspaceTag";
import { Check, DueText, PriorityMark, SnoozeText } from "./parts";

/** Long enough to see the tick, short enough not to wait for it. */
const TICK_MS = 340;
const SLIDE_MS = 170;

/** Completes an open to-do or brings a closed one back, with a tick and a way to undo it. */
export function toggle(todos: TodoStore, todo: Todo, at: string): Promise<boolean> {
  const closed = isClosed(todo);
  return todos.change(todo, closed ? RESTORE : COMPLETE, at, closed ? "restored" : "done");
}

function Meta({
  data,
  todo,
  link,
  mergeHint,
  now,
  hideWorkspace,
}: {
  data: Snapshot | null;
  todo: Todo;
  link: Link | undefined;
  mergeHint?: MergeHint;
  now: number;
  hideWorkspace?: boolean;
}) {
  const closed = isClosed(todo);
  const taskLink = link?.taskId ? link : undefined;
  const failed = taskLink && phaseOf(todo, taskLink) === "finished" && hasFailed(taskLink);
  const hasDraft = !closed && (link?.openDraftCount ?? 0) > 0;
  const merged = !closed && mergeHint?.allMerged === true;
  return (
    <View style={styles.wrap}>
      {!closed && <PriorityMark todo={todo} />}
      {todo.isNew && !closed && (
        <Txt size="small" medium tone="brandInk">
          {t.todos.isNew}
        </Txt>
      )}
      {todo.rejected && (
        <Txt size="small" tone="inkMuted">
          {t.todos.rejected}
        </Txt>
      )}
      {hasDraft && (
        <Txt size="small" medium tone="amber">
          {t.todos.draftReady}
        </Txt>
      )}
      {merged && (
        <Txt size="small" medium tone="live">
          {t.todos.merged}
        </Txt>
      )}
      {failed && (
        <Txt size="small" medium tone="danger">
          {t.todos.failed}
        </Txt>
      )}
      {isSnoozed(todo, now) && <SnoozeText todo={todo} now={now} />}
      <DueText todo={todo} now={now} />
      {data && !hideWorkspace && <WorkspaceTag data={data} id={todo.domain} />}
    </View>
  );
}

export interface TodoRowProps {
  todos: TodoStore;
  data: Snapshot | null;
  canSend: boolean;
  todo: Todo;
  link: Link | undefined;
  mergeHint?: MergeHint;
  now: number;
  /** Where to say that it was completed. */
  at: string;
  hideWorkspace?: boolean;
  selected: boolean;
  first: boolean;
  last: boolean;
  /** Both must stay the same function for as long as the list lives. */
  onOpen: (todo: Todo) => void;
  /** Without it the row can't be pushed aside. */
  swipe?: RowSwipe;
  onLater: (todo: Todo) => void;
}

export const TodoRow = memo(function TodoRow({
  todos,
  data,
  canSend,
  todo,
  link,
  mergeHint,
  now,
  at,
  hideWorkspace,
  selected,
  first,
  last,
  onOpen,
  swipe,
  onLater,
}: TodoRowProps): ReactNode {
  const c = useTheme();
  const [ticked, setTicked] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const closed = isClosed(todo);
  // The state it had when it was tapped is over once the list says so.
  useEffect(() => setTicked(false), [closed]);
  const text = plain(todo.shownText);
  const label = closed ? t.todos.restoreItem(text) : t.todos.completeItem(text);
  const finish = (after: number) => {
    clearTimeout(timer.current);
    // Not cleared when the row goes: what was tapped is done all the same.
    timer.current = setTimeout(() => {
      setTicked(false);
      void toggle(todos, todo, at).then((ok) => {
        if (!ok) swipe?.back();
      });
    }, after);
  };
  const tick = () => {
    if (ticked) {
      clearTimeout(timer.current);
      setTicked(false);
      return;
    }
    native.haptic(closed ? "tick" : "success");
    setTicked(true);
    finish(TICK_MS);
  };
  const checked = todo.done !== ticked;
  const row = (
    <Press onPress={() => onOpen(todo)} selected={selected} flat>
      {(pressed) => (
        <View style={[local.row, { backgroundColor: pressed || selected ? c.held : c.card }]}>
          {canSend ? <Check checked={checked} label={label} onPress={tick} priority={todo.priority} /> : <View style={local.alone} />}
          <View
            style={[
              styles.line,
              local.body,
              !first && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.line },
            ]}
          >
            <View style={styles.itemBody}>
              <Txt lines={3} tone={checked ? "inkMuted" : "ink"} style={(closed || (ticked && !closed)) && local.struck}>
                {text || t.common.untitled}
              </Txt>
              <Meta data={data} todo={todo} link={link} mergeHint={mergeHint} now={now} hideWorkspace={hideWorkspace} />
            </View>
            {link?.taskId && phaseOf(todo, link) === "running" && <Spinner />}
          </View>
        </View>
      )}
    </Press>
  );
  return (
    <View style={[(first || last) && local.clip, first && local.first, last && local.last]}>
      {swipe && canSend && !closed ? (
        <SwipeRow
          swipe={swipe}
          right={{ icon: "check", color: c.done, run: () => finish(SLIDE_MS) }}
          left={{ icon: "clock", color: c.amberDot, run: () => onLater(todo) }}
        >
          {row}
        </SwipeRow>
      ) : (
        row
      )}
    </View>
  );
});

const local = StyleSheet.create({
  clip: { overflow: "hidden", borderCurve: "continuous" },
  first: { borderTopLeftRadius: RADIUS, borderTopRightRadius: RADIUS },
  last: { borderBottomLeftRadius: RADIUS, borderBottomRightRadius: RADIUS },
  row: { flexDirection: "row" },
  body: { flex: 1, minHeight: 44, paddingVertical: 9, paddingRight: 14, gap: 10 },
  alone: { width: 14 },
  struck: { textDecorationLine: "line-through" },
});
