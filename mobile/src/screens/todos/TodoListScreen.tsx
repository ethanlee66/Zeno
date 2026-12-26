import { useMemo, useState, type ReactNode } from "react";
import { Bones } from "../../Bones";
import { useNow } from "../../hooks";
import { t } from "../../i18n";
import { groupsOf, inWorkspace } from "../../logic/todos.ts";
import type { Desk, Route } from "../../nav";
import { Screen } from "../../Screen";
import { Link, Note, Txt, styles } from "../../ui";
import { useTodoState } from "../../useTodos";
import { useNoticeLine } from "./parts";
import { TodoList } from "./TodoList";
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
  const { todos, nav, inbox, canSend } = desk;
  const { data, failed, dismissed } = useTodoState(todos);
  const now = useNow(30_000);
  const only = useOnly(todos, inbox.data?.workspaces);
  const { which } = route;
  const items = useMemo(() => data && groupsOf(inWorkspace(data, only), now, dismissed)[which], [data, only, now, dismissed, which]);
  const [refreshing, setRefreshing] = useState(false);
  const at = `list:${which}`;
  const notice = useNoticeLine(todos, at);
  const refresh = () => {
    setRefreshing(true);
    void todos.reload().finally(() => setRefreshing(false));
  };
  const snoozed = which === "snoozed";
  const head = (
    <>
      {data && inbox.data && <WorkspaceFilter todos={todos} workspaces={inbox.data.workspaces} now={now} />}
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void todos.reload()} />}>
          {data ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {!items && !failed && <Bones rows={6} />}
      {items?.length === 0 && (
        <Txt tone="inkMuted" style={[styles.centerText, styles.loading]}>
          {snoozed ? t.todos.noSnoozed : t.todos.noDone}
        </Txt>
      )}
    </>
  );
  return (
    <Screen
      title={snoozed ? t.todos.snoozed : t.todos.done}
      onBack={nav.back}
      onRefresh={refresh}
      refreshing={refreshing}
      footer={notice}
      body={(bits) => (
        <TodoList
          bits={bits}
          top={head}
          parts={[{ id: which, label: null, dot: "", items: items ?? [] }]}
          data={data}
          todos={todos}
          inbox={inbox.data}
          canSend={canSend}
          now={now}
          at={at}
          hideWorkspace={only !== null}
          onOpen={(todo) => nav.push({ kind: "todo", id: todo.id, domain: todo.domain })}
        />
      )}
    />
  );
}
