import { useMemo, useState, type ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import Animated, { FadeInDown, FadeOutDown } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Bones } from "../../Bones";
import { useNow } from "../../hooks";
import { t } from "../../i18n";
import { Icon } from "../../Icons";
import { Mark } from "../../Mark";
import { groupsOf, inWorkspace, liveCount } from "../../logic/todos.ts";
import { routeKey, type Desk, type Route } from "../../nav";
import { Screen } from "../../Screen";
import { Sheet } from "../../Sheet";
import { useTheme } from "../../theme";
import { IconButton, Link, Note, Txt, styles } from "../../ui";
import { useTodoState } from "../../useTodos";
import { DOCK } from "../home/Dock";
import { AddTodo } from "./AddTodo";
import { useNoticeLine } from "./parts";
import { TodoList } from "./TodoList";
import { WorkspaceFilter, useOnly } from "./WorkspaceFilter";

const HERE = "home";

/** Leads to another list. The arrow tells it from the heading of a group. */
function ListLink({ label, onPress }: { label: string; onPress: () => void }): ReactNode {
  const c = useTheme();
  return (
    <Pressable accessibilityRole="button" onPress={onPress} hitSlop={10} style={[styles.link, local.link]}>
      <Txt size="small" tone="brandInk" medium>
        {label}
      </Txt>
      <Icon name="next" size={14} color={c.brandInk} />
    </Pressable>
  );
}

export function TodoTab({
  desk,
  computer,
  selected,
  onOpen,
}: {
  desk: Desk;
  computer: ReactNode;
  selected: string | null;
  onOpen: (r: Route) => void;
}): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const { todos, inbox, canSend } = desk;
  const { data, failed, dismissed } = useTodoState(todos);
  const now = useNow(30_000);
  const only = useOnly(todos, inbox.data?.workspaces);
  const groups = useMemo(() => data && groupsOf(inWorkspace(data, only), now, dismissed), [data, only, now, dismissed]);
  const [adding, setAdding] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const notice = useNoticeLine(todos, HERE);
  const refresh = () => {
    setRefreshing(true);
    void todos.reload().finally(() => setRefreshing(false));
  };
  const close = () => setAdding(false);
  const total = groups ? liveCount(groups) : 0;
  const parts = useMemo(
    () =>
      groups
        ? [
            { id: "handoff", label: t.todos.handoff, dot: c.live, items: groups.handoff },
            { id: "running", label: t.todos.running, dot: c.ai, items: groups.running },
            { id: "open", label: total > groups.open.length ? t.todos.open : null, dot: c.inkMuted, items: groups.open },
          ]
        : [],
    [groups, total, c],
  );
  const head = (
    <>
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void todos.reload()} />}>
          {data ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {!groups && !failed && <Bones rows={6} />}
      {groups && total === 0 && (
        <View style={local.empty}>
          <Mark size={104} happy />
          <Txt size="heading" medium tone="inkSoft">
            {t.todos.empty}
          </Txt>
        </View>
      )}
    </>
  );
  const rest = groups && (
    <View style={[styles.line, local.rest]}>
      {(["snoozed", "done"] as const).map(
        (which) =>
          groups[which].length > 0 && (
            <ListLink
              key={which}
              label={`${t.todos[which]} ${groups[which].length}`}
              onPress={() => onOpen({ kind: "todoList", which })}
            />
          ),
      )}
    </View>
  );
  return (
    <>
      <Screen
        left={
          data && inbox.data ? (
            <WorkspaceFilter todos={todos} workspaces={inbox.data.workspaces} now={now} counts bar />
          ) : null
        }
        right={
          <>
            {canSend && inbox.data && (
              <IconButton name="plus" label={t.todos.addTitle} onPress={() => setAdding(true)} />
            )}
            {computer}
          </>
        }
        onRefresh={refresh}
        refreshing={refreshing}
        bottom={DOCK}
        body={(bits) => (
          <TodoList
            bits={bits}
            top={head}
            end={rest}
            parts={parts}
            data={data}
            todos={todos}
            inbox={inbox.data}
            canSend={canSend}
            now={now}
            at={HERE}
            hideWorkspace={only !== null}
            pushes
            isSelected={(todo) => selected === routeKey({ kind: "todo", id: todo.id, domain: todo.domain })}
            onOpen={(todo) => onOpen({ kind: "todo", id: todo.id, domain: todo.domain })}
          />
        )}
      />
      {notice && (
        <Animated.View
          entering={FadeInDown.duration(220)}
          exiting={FadeOutDown.duration(180)}
          style={[local.notice, { bottom: Math.max(insets.bottom, 10) + DOCK - 4 }]}
        >
          {notice}
        </Animated.View>
      )}
      {inbox.data && (
        <Sheet open={adding} onClose={close} title={t.todos.addTitle}>
          <AddTodo todos={todos} workspaces={inbox.data.workspaces} now={now} at={HERE} only={only} onDone={close} />
        </Sheet>
      )}
    </>
  );
}

const local = StyleSheet.create({
  rest: { gap: 20, minHeight: 44, paddingHorizontal: 4 },
  link: { flexDirection: "row", alignItems: "center", justifyContent: "flex-start", gap: 2 },
  empty: { alignItems: "center", gap: 20, paddingTop: 120, paddingBottom: 40 },
  notice: { position: "absolute", left: 16, right: 16, alignSelf: "center" },
});
