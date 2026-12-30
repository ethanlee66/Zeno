import { useCallback, useMemo, useRef, useState, type ReactNode } from "react";
import { StyleSheet, View, useWindowDimensions } from "react-native";
import { GestureDetector } from "react-native-gesture-handler";
import Animated, { FadeOut, LinearTransition } from "react-native-reanimated";
import type { Snapshot } from "../../logic/model.ts";
import type { TodoStore } from "../../logic/todoStore.ts";
import { todoKey, type Todo, type TodoData } from "../../logic/todos.ts";
import type { ScrollBits } from "../../Screen";
import { useRowSwipe } from "../../SwipeRow";
import { Label } from "../../ui";
import { TodoRow } from "./TodoRow";
import { WhenSheet, type Asked } from "./WhenSheet";

/** To-dos under one heading; `label` null: they need none. */
export interface Part {
  id: string;
  label: string | null;
  dot: string;
  items: Todo[];
}
type Line =
  | { key: string; label: string; dot: string; count: number }
  | { key: string; todo: Todo; first: boolean; last: boolean };

const linesOf = (parts: Part[]): Line[] =>
  parts.flatMap(({ id, label, dot, items }): Line[] => {
    if (!items.length) return [];
    const head: Line[] = label ? [{ key: `label:${id}`, label, dot, count: items.length }] : [];
    const last = items.length - 1;
    return [...head, ...items.map((todo, i) => ({ key: todoKey(todo), todo, first: i === 0, last: i === last }))];
  });

const MOVE = LinearTransition.duration(260);
const LEAVE = FadeOut.duration(140);

/** Any number of to-dos; only those near the screen are drawn. */
export function TodoList({
  bits,
  top,
  end,
  parts,
  data,
  todos,
  inbox,
  canSend,
  now,
  at,
  hideWorkspace,
  pushes,
  isSelected,
  onOpen,
}: {
  bits: ScrollBits;
  /** Goes before the first row, if anything. */
  top?: ReactNode;
  end?: ReactNode;
  parts: Part[];
  data: TodoData | null;
  todos: TodoStore;
  inbox: Snapshot | null;
  canSend: boolean;
  now: number;
  at: string;
  hideWorkspace?: boolean;
  /** Rows can be pushed aside. Not where that would close the screen. */
  pushes?: boolean;
  isSelected?: (todo: Todo) => boolean;
  onOpen: (todo: Todo) => void;
}): ReactNode {
  const { width } = useWindowDimensions();
  const { swipe, pan } = useRowSwipe(width);
  const [asked, setAsked] = useState<Asked | null>(null);
  const latest = useRef(onOpen);
  latest.current = onOpen;
  const open = useCallback((todo: Todo) => latest.current(todo), []);
  const later = useCallback((todo: Todo) => setAsked({ what: "snooze", todo }), []);
  const lines = useMemo(() => linesOf(parts), [parts]);
  const list = (
    <Animated.FlatList
      {...bits}
      ref={bits.ref as never}
      style={local.fill}
      data={lines}
      keyExtractor={(line) => line.key}
      contentContainerStyle={[bits.contentContainerStyle, local.close]}
      itemLayoutAnimation={MOVE}
      initialNumToRender={12}
      maxToRenderPerBatch={6}
      windowSize={5}
      ListHeaderComponent={<View style={[local.top, lines[0] && !("label" in lines[0]) && local.apart]}>{top}</View>}
      ListFooterComponent={<View>{end}</View>}
      renderItem={({ item: line }) =>
        "label" in line ? (
          <View style={local.label}>
            <Label dot={line.dot} count={line.count}>
              {line.label}
            </Label>
          </View>
        ) : (
          <Animated.View exiting={LEAVE}>
            <TodoRow
              todos={todos}
              data={inbox}
              canSend={canSend}
              todo={line.todo}
              link={data?.links[line.key]}
              mergeHint={data?.mergeHints?.[line.key]}
              now={now}
              at={at}
              hideWorkspace={hideWorkspace}
              selected={isSelected?.(line.todo) ?? false}
              first={line.first}
              last={line.last}
              onOpen={open}
              swipe={pushes ? swipe : undefined}
              onLater={later}
            />
          </Animated.View>
        )
      }
    />
  );
  return (
    <>
      {pushes ? <GestureDetector gesture={pan}>{list}</GestureDetector> : list}
      <WhenSheet asked={asked} todos={todos} now={now} at={at} onClose={() => setAsked(null)} />
    </>
  );
}

const local = StyleSheet.create({
  fill: { flex: 1 },
  close: { gap: 0 },
  top: { gap: 10 },
  // A label brings its own room.
  apart: { paddingBottom: 10 },
  label: { paddingTop: 12, paddingBottom: 6 },
});
