import { useEffect, useMemo, useRef, type ReactNode } from "react";
import { ScrollView, StyleSheet, View, type ScrollViewInstance } from "react-native";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { t } from "../../i18n";
import type { Workspace } from "../../logic/model.ts";
import type { TodoStore } from "../../logic/todoStore.ts";
import { groupsOf, inWorkspace, liveCount } from "../../logic/todos.ts";
import { isReduced } from "../../motion";
import { useTheme } from "../../theme";
import { Dot } from "../../ui";
import { useTodoState } from "../../useTodos";
import { Chip } from "./WhenPicker";

/** The workspace the lists are limited to; `null` when it is gone or there is nothing to choose. */
export function useOnly(todos: TodoStore, workspaces: Workspace[] | undefined): string | null {
  const { only } = useTodoState(todos);
  if (!workspaces || workspaces.length < 2) return null;
  return workspaces.some((w) => w.id === only) ? only : null;
}

/** `counts`: how much there is to do in each. `bar`: it stands in the bar, next to the buttons. */
export function WorkspaceFilter({
  todos,
  workspaces,
  now,
  counts,
  bar,
}: {
  todos: TodoStore;
  workspaces: Workspace[];
  now: number;
  counts?: boolean;
  bar?: boolean;
}): ReactNode {
  const c = useTheme();
  const { data } = useTodoState(todos);
  const only = useOnly(todos, workspaces);
  const count = useMemo(
    () =>
      new Map(counts && data ? workspaces.map((w) => [w.id, liveCount(groupsOf(inWorkspace(data, w.id), now))]) : []),
    [counts, data, workspaces, now],
  );
  const view = useRef<ScrollViewInstance>(null);
  const places = useRef(new Map<string, number>());
  // The chosen one is always in sight, with a part of the one before it.
  const show = (id: string | null) => view.current?.scrollTo({ x: Math.max(0, (places.current.get(id ?? "") ?? 0) - 48), animated: !isReduced() });
  useEffect(() => show(only), [only]);
  if (workspaces.length < 2) return null;
  const pick = (id: string | null) => {
    if (id === only) return;
    native.haptic("step");
    todos.showOnly(id);
  };
  return (
    <View style={bar ? local.inBar : local.wide}>
      <ScrollView
        ref={view}
        horizontal
        showsHorizontalScrollIndicator={false}
        contentContainerStyle={local.chips}
      >
        <Chip label={t.todos.all} selected={only === null} onPress={() => pick(null)} />
        {workspaces.map((w) => (
          <View
            key={w.id}
            onLayout={(e) => {
              const placed = places.current.has(w.id);
              places.current.set(w.id, e.nativeEvent.layout.x);
              if (!placed && w.id === only) show(only);
            }}
          >
            <Chip
              label={w.label}
              count={count.get(w.id)}
              selected={w.id === only}
              // Once more on the chosen one shows everything again.
              onPress={() => pick(w.id === only ? null : w.id)}
              left={<Dot color={w.color ?? c.inkMuted} />}
            />
          </View>
        ))}
      </ScrollView>
      {bar && (
        <View
          pointerEvents="none"
          style={[local.end, { backgroundImage: `linear-gradient(to right, ${c.shell}00, ${c.shell})` }]}
        />
      )}
    </View>
  );
}

const local = StyleSheet.create({
  // Reaches the edges of the screen, so chips do not end in the middle of nothing.
  wide: { marginHorizontal: -16 },
  inBar: { marginLeft: -16 },
  chips: { gap: 6, paddingHorizontal: 16 },
  end: { position: "absolute", right: 0, top: 0, bottom: 0, width: 16 },
});
