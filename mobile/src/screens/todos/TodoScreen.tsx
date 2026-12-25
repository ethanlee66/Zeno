import { useEffect, useRef, useState, type ComponentProps, type ReactNode } from "react";
import { RefreshControl, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { Bones } from "../../Bones";
import { useNow } from "../../hooks";
import { t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { parseCard } from "../../logic/model.ts";
import {
  findTodo,
  hasFailed,
  isClosed,
  isOver,
  isSnoozed,
  phaseOf,
  todoKey,
  type Link as TaskLink,
  type Todo,
} from "../../logic/todos.ts";
import { routeKey, type Desk, type Route } from "../../nav";
import { BAR, TopBar } from "../../Screen";
import { SpreadButton } from "../../Spread";
import { useTheme } from "../../theme";
import { Dot, Link, Note, Press, Txt, styles } from "../../ui";
import { useTodoState } from "../../useTodos";
import { Composer } from "../chat/Composer";
import { ThreadPage } from "../chat/Thread";
import { WorkspaceTag } from "../home/WorkspaceTag";
import { DueText, PriorityMark, Rich, SnoozeText, taskState, useNoticeLine } from "./parts";
import { Reading } from "./Reading";
import { toggle } from "./TodoRow";
import { WhenSheet, type Asked } from "./WhenSheet";

function Title({ desk, todo, now }: { desk: Desk; todo: Todo; now: number }) {
  const { data } = desk.inbox;
  return (
    <View style={styles.titleBlock}>
      <Rich text={todo.shownText || t.common.untitled} bold />
      <View style={styles.wrap}>
        <PriorityMark todo={todo} />
        {isClosed(todo) && (
          <Txt size="small" medium tone="inkSoft">
            {todo.rejected ? t.todos.rejected : t.todos.done}
          </Txt>
        )}
        {isSnoozed(todo, now) && <SnoozeText todo={todo} now={now} />}
        <DueText todo={todo} now={now} />
        {data && <WorkspaceTag data={data} id={todo.domain} />}
        {todo.tags.map((tag) => (
          <Txt key={tag} size="small" tone="inkMuted">
            #{tag}
          </Txt>
        ))}
      </View>
    </View>
  );
}

/** Something to do with the to-do. `main` stands out, the others stay quiet beside it. */
function Action({ icon, label, onPress, main }: {
  icon: ComponentProps<typeof Icon>["name"];
  label: string;
  onPress: () => void;
  main?: boolean;
}) {
  const c = useTheme();
  const look = main
    ? { rest: c.brand, down: c.brandPressed, ink: c.onBrand, icon: c.onBrand, shadow: undefined }
    : { rest: c.card, down: c.held, ink: c.ink, icon: c.inkSoft, shadow: c.cardShadow };
  return (
    <Press onPress={onPress} slop={3} style={main ? local.main : local.other}>
      {(pressed) => (
        <View style={[local.action, { backgroundColor: pressed ? look.down : look.rest, boxShadow: look.shadow }]}>
          <Icon name={icon} size={18} color={look.icon} />
          <Txt medium lines={1} style={[local.actionText, { color: look.ink }]}>
            {label}
          </Txt>
        </View>
      )}
    </Press>
  );
}

function Actions({ desk, todo, now, at }: { desk: Desk; todo: Todo; now: number; at: string }) {
  const [asked, setAsked] = useState<Asked | null>(null);
  const flip = () => {
    native.haptic(isClosed(todo) ? "tick" : "success");
    void toggle(desk.todos, todo, at);
  };
  if (isClosed(todo)) {
    return (
      <View style={local.actions}>
        <Action icon="undo" label={t.todos.restore} onPress={flip} />
      </View>
    );
  }
  return (
    <View style={local.actions}>
      <Action icon="check" main label={todo.awaiting ? t.todos.completeConfirm : t.todos.complete} onPress={flip} />
      <Action icon="calendar" label={t.todos.reschedule} onPress={() => setAsked({ what: "due", todo })} />
      <Action icon="clock" label={t.todos.later} onPress={() => setAsked({ what: "snooze", todo })} />
      <WhenSheet asked={asked} todos={desk.todos} now={now} at={at} onClose={() => setAsked(null)} />
    </View>
  );
}

/** Zeno's task on this to-do; the conversation is on its own screen. */
function TaskRow({ todo, link, onOpen }: { todo: Todo; link: TaskLink; onOpen: () => void }) {
  const c = useTheme();
  const failed = hasFailed(link);
  return (
    <Press onPress={onOpen}>
      {(pressed) => (
        <View
          style={[
            styles.line,
            styles.card,
            local.task,
            { backgroundColor: pressed ? c.held : c.card, boxShadow: c.cardShadow },
          ]}
        >
          {phaseOf(todo, link) === "running" ? <Spinner size={16} /> : <Dot color={failed ? c.danger : c.ai} />}
          <Txt size="small" tone="inkMuted">
            {t.todos.task}
          </Txt>
          <Txt size="small" medium tone={failed ? "danger" : "ink"} style={styles.shrink}>
            {taskState(link)}
          </Txt>
          <Icon name="next" size={16} color={c.inkMuted} />
        </View>
      )}
    </Press>
  );
}

/** Hands the to-do to Zeno and opens the task once it has started. */
function Give({ desk, todo, onStarted }: { desk: Desk; todo: Todo; onStarted: (id: string) => void }) {
  const { todos, inbox } = desk;
  const key = todoKey(todo);
  const start = useTodoState(todos).starts[key];
  const [text, setText] = useState(() => todos.unsent.get(key) ?? "");
  // How it ended, also when the screen was closed and opened again meanwhile.
  useEffect(() => setText(todos.unsent.get(key) ?? ""), [todos, key, start]);
  const type = (next: string) => {
    todos.unsent.set(key, next);
    setText(next);
    todos.clearStart(key);
  };
  const send = async () => {
    const message = text.trim();
    if (!message) return;
    native.haptic("tick");
    const started = await todos.start(todo, message);
    if (!started) {
      native.haptic("failure");
      return;
    }
    native.haptic("success");
    const card = started.card && parseCard(started.card);
    inbox.apply({ outcome: "started", card: card ?? undefined });
    onStarted(started.id);
  };
  const sending = start === null;
  return (
    <Composer
      text={text}
      onText={type}
      placeholder={t.todos.give}
      running={false}
      sending={sending}
      onSend={() => void send()}
      blocked={desk.canSend ? null : t.task.viewOnly}
    >
      {sending && (
        <View accessibilityLiveRegion="polite" style={[styles.line, styles.inset]}>
          <Spinner />
          <Txt tone="inkSoft">{t.outcome.starting}</Txt>
        </View>
      )}
      {start && (
        <Note tone={start.problem === "starting" ? "plain" : "amber"}>
          {start.detail
            ? `${t.todos.problem[start.problem]}\n${start.detail}`
            : t.todos.problem[start.problem]}
        </Note>
      )}
    </Composer>
  );
}

export function TodoScreen({
  route,
  desk,
  active,
}: {
  route: Extract<Route, { kind: "todo" }>;
  desk: Desk;
  active: boolean;
}): ReactNode {
  const c = useTheme();
  const insets = useSafeAreaInsets();
  const { todos, nav, canSend } = desk;
  const { data, failed } = useTodoState(todos);
  const now = useNow(30_000);
  const [refreshing, setRefreshing] = useState(false);
  const at = routeKey(route);
  const notice = useNoticeLine(todos, at);
  const todo = data && findTodo(data, route);
  const link = todo ? data?.links[todoKey(todo)] : undefined;
  const talks = todo !== null && !isClosed(todo) && (!link || isOver(link));
  const watching = useRef(active);
  useEffect(() => {
    watching.current = active;
    return () => {
      watching.current = false;
    };
  }, [active]);
  const openTask = (id: string) => nav.push({ kind: "card", id });
  const refresh = () => {
    setRefreshing(true);
    void todos.reload().finally(() => setRefreshing(false));
  };
  const input = todo && talks && (
    <Give desk={desk} todo={todo} onStarted={(id) => watching.current && openTask(id)} />
  );
  return (
    <ThreadPage active={active} bar={<TopBar title={t.todos.title} onBack={nav.back} right={<SpreadButton />} />} input={input}>
      {(end) => (
        <ScrollView
          style={styles.fill}
          keyboardShouldPersistTaps="handled"
          showsVerticalScrollIndicator={false}
          contentContainerStyle={[
            styles.column,
            local.page,
            { paddingTop: insets.top + BAR + 18, paddingBottom: Math.max(end, insets.bottom) + 20 },
          ]}
          refreshControl={
            <RefreshControl
              refreshing={refreshing}
              onRefresh={refresh}
              progressViewOffset={insets.top + BAR}
              colors={[c.brand]}
              progressBackgroundColor={c.card}
            />
          }
        >
          {failed && (
            <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void todos.reload()} />}>
              {data ? t.common.stale : t.common.loadFailed}
            </Note>
          )}
          {!data && !failed && <Bones rows={3} bare />}
          {data && !todo && <Note>{t.todos.missing}</Note>}
          {todo && (
            <>
              <Title desk={desk} todo={todo} now={now} />
              {canSend && <Actions desk={desk} todo={todo} now={now} at={at} />}
              {notice}
              {link && <TaskRow todo={todo} link={link} onOpen={() => openTask(link.taskId)} />}
              <Reading todo={todo} hasTask={link !== undefined} />
            </>
          )}
        </ScrollView>
      )}
    </ThreadPage>
  );
}

const local = StyleSheet.create({
  page: { paddingHorizontal: 16, gap: 12 },
  actions: { flexDirection: "row", gap: 8, width: "100%", maxWidth: 420 },
  main: { flexGrow: 1.5, flexShrink: 1, flexBasis: 0 },
  other: { flexGrow: 1, flexShrink: 1, flexBasis: 0 },
  action: {
    height: 42,
    borderRadius: 21,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: 5,
    paddingHorizontal: 8,
  },
  actionText: { fontSize: 15, lineHeight: 20, flexShrink: 1 },
  task: { minHeight: 46, paddingHorizontal: 14, gap: 8 },
});
