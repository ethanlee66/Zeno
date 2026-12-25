import { useMemo, type ReactNode } from "react";
import { ScrollView, StyleSheet } from "react-native";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { t } from "../../i18n";
import type { Workspace } from "../../logic/model.ts";
import type { TodoStore } from "../../logic/todoStore.ts";
import { groupsOf, inWorkspace, liveCount } from "../../logic/todos.ts";
import { animateLayout } from "../../motion";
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

/** `counts`: how much there is to do in each. */
export function WorkspaceFilter({
  todos,
  workspaces,
  now,
  counts,
}: {
  todos: TodoStore;
  workspaces: Workspace[];
  now: number;
  counts?: boolean;
}): ReactNode {
  const c = useTheme();
  const { data } = useTodoState(todos);
  const only = useOnly(todos, workspaces);
  const count = useMemo(
    () =>
      new Map(counts && data ? workspaces.map((w) => [w.id, liveCount(groupsOf(inWorkspace(data, w.id), now))]) : []),
    [counts, data, workspaces, now],
  );
  if (workspaces.length < 2) return null;
  const pick = (id: string | null) => {
    if (id === only) return;
    native.haptic("tick");
    animateLayout();
    todos.showOnly(id);
  };
  return (
    <ScrollView
      horizontal
      showsHorizontalScrollIndicator={false}
      style={local.bar}
      contentContainerStyle={local.chips}
    >
      <Chip label={t.todos.all} selected={only === null} onPress={() => pick(null)} />
      {workspaces.map((w) => (
        <Chip
          key={w.id}
          label={w.label}
          count={count.get(w.id)}
          selected={w.id === only}
          // Once more on the chosen one shows everything again.
          onPress={() => pick(w.id === only ? null : w.id)}
          left={<Dot color={w.color ?? c.inkMuted} />}
        />
      ))}
    </ScrollView>
  );
}

const local = StyleSheet.create({
  // Reaches both edges of the screen, so chips do not end in the middle of nothing.
  bar: { marginHorizontal: -16, flexGrow: 0 },
  chips: { gap: 8, paddingHorizontal: 16, paddingVertical: 4 },
});
