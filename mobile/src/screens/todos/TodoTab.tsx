import { useMemo, useState, type ReactNode } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import Animated, { FadeInDown, FadeOutDown } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { Bones } from "../../Bones";
import { useNow } from "../../hooks";
import { t } from "../../i18n";
import { Mark } from "../../Mark";
import { groupsOf, inWorkspace, liveCount, type TodoSegment } from "../../logic/todos.ts";
import { routeKey, type Desk, type Route } from "../../nav";
import { Screen } from "../../Screen";
import { Sheet } from "../../Sheet";
import { useTheme } from "../../theme";
import { IconButton, Link, Note, Txt } from "../../ui";
import { useTodoState } from "../../useTodos";
import { DOCK } from "../home/Dock";
import { AddTodo } from "./AddTodo";
import { useNoticeLine } from "./parts";
import { TodoList } from "./TodoList";
import { Chip } from "./WhenPicker";
import { WorkspaceFilter, useOnly } from "./WorkspaceFilter";

const HERE = "home";

export function TodoTab({
  desk,
  computer,
  segment,
  onSegment,
  selected,
  onOpen,
}: {
  desk: Desk;
  computer: ReactNode;
  segment: TodoSegment;
  onSegment: (segment: TodoSegment) => void;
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
  const parts = useMemo(() => {
    if (!groups) return [];
    if (segment === "done") return [{ id: "done", label: null, dot: "", items: groups.done }];
    if (segment === "snoozed") return [{ id: "snoozed", label: null, dot: "", items: groups.snoozed }];
    return [
      { id: "handoff", label: t.todos.handoff, dot: c.live, items: groups.handoff },
      { id: "running", label: t.todos.running, dot: c.ai, items: groups.running },
      { id: "open", label: total > groups.open.length ? t.todos.open : null, dot: c.inkMuted, items: groups.open },
    ];
  }, [groups, segment, total, c]);
  const pickSegment = (next: TodoSegment) => {
    if (next === segment) return;
    native.haptic("step");
    onSegment(next);
  };
  const segmentEmpty =
    groups !== null &&
    ((segment === "open" && total === 0) ||
      (segment === "done" && groups.done.length === 0) ||
      (segment === "snoozed" && groups.snoozed.length === 0));
  const emptyText =
    segment === "done" ? t.todos.noDone : segment === "snoozed" ? t.todos.noSnoozed : t.todos.empty;
  const head = (
    <>
      {groups && (
        <View style={local.segmentsWrap}>
          <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={local.segments}>
            <Chip
              label={t.todos.activeSegment}
              count={total}
              selected={segment === "open"}
              onPress={() => pickSegment("open")}
            />
            <Chip
              label={t.todos.done}
              count={groups.done.length}
              selected={segment === "done"}
              onPress={() => pickSegment("done")}
            />
            {(groups.snoozed.length > 0 || segment === "snoozed") && (
              <Chip
                label={t.todos.snoozed}
                count={groups.snoozed.length}
                selected={segment === "snoozed"}
                onPress={() => pickSegment("snoozed")}
              />
            )}
          </ScrollView>
        </View>
      )}
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void todos.reload()} />}>
          {data ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {!groups && !failed && <Bones rows={6} />}
      {segmentEmpty && (
        <View style={local.empty}>
          <Mark size={104} happy />
          <Txt size="heading" medium tone="inkSoft">
            {emptyText}
          </Txt>
        </View>
      )}
    </>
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
            parts={parts}
            data={data}
            todos={todos}
            inbox={inbox.data}
            canSend={canSend}
            now={now}
            at={HERE}
            hideWorkspace={only !== null}
            pushes={segment === "open"}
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
  segmentsWrap: { marginHorizontal: -16 },
  segments: { gap: 6, paddingHorizontal: 16 },
  empty: { alignItems: "center", gap: 20, paddingTop: 96, paddingBottom: 40 },
  notice: { position: "absolute", left: 16, right: 16, alignSelf: "center" },
});
