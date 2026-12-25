import { useCallback, useMemo, useState, type ReactNode } from "react";
import { ActivityIndicator, StyleSheet, View } from "react-native";
import type { LinkState } from "../../../modules/zeno-link/src/ZenoLink";
import { useNow } from "../../hooks";
import { t } from "../../i18n";
import { MAIN } from "../../logic/chat.ts";
import { groupsOf, inWorkspace, liveCount, todoKey, type Todo } from "../../logic/todos.ts";
import { animateLayout } from "../../motion";
import { routeKey, type Desk, type Route } from "../../nav";
import { useTheme } from "../../theme";
import { IconButton, Label, Link, Note, Screen, Txt, styles } from "../../ui";
import { useTodoState } from "../../useTodos";
import { AskBar, CHAT, ConnectionMark } from "../home/bars";
import { AddTodo } from "./AddTodo";
import { useLimit, useNoticeLine } from "./parts";
import { TodoRow } from "./TodoRow";
import { WorkspaceFilter, useOnly } from "./WorkspaceFilter";

const HERE = "home";

export function TodoTab({
  desk,
  link,
  tabs,
  shown,
  selected,
  onOpen,
}: {
  desk: Desk;
  link: LinkState;
  tabs: ReactNode;
  shown: boolean;
  selected: string | null;
  onOpen: (r: Route) => void;
}): ReactNode {
  const c = useTheme();
  const { todos, inbox, canSend } = desk;
  const { data, failed } = useTodoState(todos);
  const now = useNow(30_000);
  const only = useOnly(todos, inbox.data?.workspaces);
  const groups = useMemo(() => data && groupsOf(inWorkspace(data, only), now), [data, only, now]);
  const { limit, more } = useLimit();
  const [adding, setAdding] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const notice = useNoticeLine(todos, HERE);
  const refresh = () => {
    setRefreshing(true);
    void todos.reload().finally(() => setRefreshing(false));
  };
  const setForm = useCallback((open: boolean) => {
    animateLayout();
    setAdding(open);
  }, []);
  const close = useCallback(() => setForm(false), [setForm]);

  let left = limit;
  const group = (label: string | null, dot: string, items: Todo[]) => {
    const rows = items.slice(0, left);
    left -= rows.length;
    if (!rows.length) return null;
    return (
      <View>
        {label && (
          <Label dot={dot} count={items.length}>
            {label}
          </Label>
        )}
        {rows.map((todo) => {
          const route: Route = { kind: "todo", id: todo.id, domain: todo.domain };
          return (
            <TodoRow
              key={todoKey(todo)}
              desk={desk}
              todo={todo}
              link={data?.links[todoKey(todo)]}
              now={now}
              at={HERE}
              selected={selected === routeKey(route)}
              onOpen={() => onOpen(route)}
            />
          );
        })}
      </View>
    );
  };
  const total = groups ? liveCount(groups) : 0;
  const ask = !adding && selected !== CHAT;
  return (
    <Screen
      below={tabs}
      right={
        <>
          {canSend && inbox.data && !adding && (
            <IconButton name="plus" label={t.todos.addTitle} onPress={() => setForm(true)} />
          )}
          <ConnectionMark link={link} onPress={() => onOpen({ kind: "status" })} />
        </>
      }
      onRefresh={refresh}
      refreshing={refreshing}
      footer={
        (notice || ask) && (
          <>
            {notice}
            {ask && <AskBar onPress={() => onOpen({ kind: "chat", id: MAIN })} />}
          </>
        )
      }
    >
      {adding && inbox.data && (
        <AddTodo
          todos={todos}
          workspaces={inbox.data.workspaces}
          now={now}
          at={HERE}
          only={only}
          shown={shown}
          onClose={close}
        />
      )}
      {data && inbox.data && !adding && (
        <WorkspaceFilter todos={todos} workspaces={inbox.data.workspaces} now={now} counts />
      )}
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void todos.reload()} />}>
          {data ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {!groups && !failed && <ActivityIndicator color={c.brand} style={styles.loading} />}
      {groups && (
        <>
          {total === 0 && (
            <Txt tone="inkMuted" style={[styles.centerText, styles.loading]}>
              {t.todos.empty}
            </Txt>
          )}
          {group(t.todos.handoff, c.amberDot, groups.handoff)}
          {group(t.todos.running, c.ai, groups.running)}
          {group(total > groups.open.length ? t.todos.open : null, c.inkMuted, groups.open)}
          {total > limit && <Link label={t.todos.more} onPress={more} />}
          <View style={[styles.line, styles.inset, local.rest]}>
            {groups.snoozed.length > 0 && (
              <Link
                label={`${t.todos.snoozed} ${groups.snoozed.length}`}
                onPress={() => onOpen({ kind: "todoList", which: "snoozed" })}
              />
            )}
            <Link label={t.todos.done} onPress={() => onOpen({ kind: "todoList", which: "done" })} />
          </View>
        </>
      )}
    </Screen>
  );
}

const local = StyleSheet.create({ rest: { gap: 24, minHeight: 44 } });
