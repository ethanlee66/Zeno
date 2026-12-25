import { useMemo, useState, type ReactNode } from "react";
import { ActivityIndicator, View } from "react-native";
import { useNow } from "../../hooks";
import { t } from "../../i18n";
import { groupsOf, inWorkspace, todoKey } from "../../logic/todos.ts";
import type { Desk, Route } from "../../nav";
import { useTheme } from "../../theme";
import { Link, Note, Screen, Txt, styles } from "../../ui";
import { useTodoState } from "../../useTodos";
import { useLimit, useNoticeLine } from "./parts";
import { TodoRow } from "./TodoRow";
import { WorkspaceFilter, useOnly } from "./WorkspaceFilter";

/** What is put off until later, or what is done. */
export function TodoListScreen({
  route,
  desk,
}: {
  route: Extract<Route, { kind: "todoList" }>;
  desk: Desk;
  active: boolean;
}): ReactNode {
  const c = useTheme();
  const { todos, nav, inbox } = desk;
  const { data, failed } = useTodoState(todos);
  const now = useNow(30_000);
  const only = useOnly(todos, inbox.data?.workspaces);
  const items = useMemo(
    () => data && groupsOf(inWorkspace(data, only), now)[route.which],
    [data, only, now, route.which],
  );
  const { limit, more } = useLimit();
  const [refreshing, setRefreshing] = useState(false);
  const at = `list:${route.which}`;
  const notice = useNoticeLine(todos, at);
  const refresh = () => {
    setRefreshing(true);
    void todos.reload().finally(() => setRefreshing(false));
  };
  const snoozed = route.which === "snoozed";
  return (
    <Screen
      title={snoozed ? t.todos.snoozed : t.todos.done}
      onBack={nav.back}
      onRefresh={refresh}
      refreshing={refreshing}
      footer={notice}
    >
      {data && inbox.data && <WorkspaceFilter todos={todos} workspaces={inbox.data.workspaces} now={now} />}
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void todos.reload()} />}>
          {data ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {!items && !failed && <ActivityIndicator color={c.brand} style={styles.loading} />}
      {items?.length === 0 && (
        <Txt tone="inkMuted" style={[styles.centerText, styles.loading]}>
          {snoozed ? t.todos.noSnoozed : t.todos.noDone}
        </Txt>
      )}
      <View>
        {items?.slice(0, limit).map((todo) => (
          <TodoRow
            key={todoKey(todo)}
            desk={desk}
            todo={todo}
            link={data?.links[todoKey(todo)]}
            now={now}
            at={at}
            selected={false}
            onOpen={() => nav.push({ kind: "todo", id: todo.id, domain: todo.domain })}
          />
        ))}
      </View>
      {items && items.length > limit && <Link label={t.todos.more} onPress={more} />}
    </Screen>
  );
}
