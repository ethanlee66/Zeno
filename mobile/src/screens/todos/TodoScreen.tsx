import { useEffect, useRef, useState, type ComponentProps, type ReactNode } from "react";
import { ActivityIndicator, RefreshControl, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import native from "../../../modules/zeno-link/src/ZenoLink";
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
  type Change,
  type Link as TaskLink,
  type Todo,
} from "../../logic/todos.ts";
import type { Said } from "../../logic/todoStore.ts";
import { dayOf, addDays, dueChoices, morningOf, onDay, snoozeChoices, wall } from "../../logic/todoTime.ts";
import { animateLayout } from "../../motion";
import { routeKey, type Desk, type Route } from "../../nav";
import { useTheme, type Theme } from "../../theme";
import { Dot, Header, Link, Note, Press, Txt, styles } from "../../ui";
import { useTodoState } from "../../useTodos";
import { Composer } from "../chat/Composer";
import { ThreadPage } from "../chat/Thread";
import { WorkspaceTag } from "../home/WorkspaceTag";
import { DueText, PriorityMark, Rich, SnoozeText, taskState, useNoticeLine } from "./parts";
import { Reading } from "./Reading";
import { toggle } from "./TodoRow";
import { WhenPicker } from "./WhenPicker";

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

/** `down`: the background while pressed. `open`: its choices are shown below. */
function actionLook(c: Theme, main?: boolean, open?: boolean) {
  if (main) return { bg: c.brand, down: c.brandPressed, ink: c.onBrand, line: "transparent" };
  if (open) return { bg: c.brandTint, down: c.brandBorder, ink: c.brandInk, line: c.brandBorder };
  return { bg: "transparent", down: c.pill, ink: c.inkSoft, line: c.line };
}

/** Something to do with the to-do, only as large as its label. */
function Action({
  icon,
  label,
  onPress,
  main,
  open,
}: {
  icon: ComponentProps<typeof Icon>["name"];
  label: string;
  onPress: () => void;
  main?: boolean;
  /** Its choices are shown below. */
  open?: boolean;
}) {
  const c = useTheme();
  const look = actionLook(c, main, open);
  return (
    <Press onPress={onPress} expanded={open} slop={5}>
      {(pressed) => (
        <View
          style={[styles.line, local.action, { backgroundColor: pressed ? look.down : look.bg, borderColor: look.line }]}
        >
          <Icon name={icon} size={16} color={look.ink} />
          <Txt size="small" medium style={{ color: look.ink }}>
            {label}
          </Txt>
        </View>
      )}
    </Press>
  );
}

function Actions({ desk, todo, now, at }: { desk: Desk; todo: Todo; now: number; at: string }) {
  const [open, setOpen] = useState<"due" | "snooze" | null>(null);
  const today = dayOf(new Date(now));
  const show = (next: "due" | "snooze" | null) => {
    animateLayout();
    setOpen(next);
  };
  const apply = (change: Change, said: Said) => {
    native.haptic("tick");
    show(null);
    void desk.todos.change(todo, change, at, said);
  };
  if (isClosed(todo)) {
    return (
      <View style={[styles.line, styles.inset]}>
        <Action icon="undo" label={t.todos.restore} onPress={() => void toggle(desk.todos, todo, at)} />
      </View>
    );
  }
  const setDue = (due: string | null) => apply({ due }, "due");
  const setSnooze = (snooze: string | null) => apply({ snooze }, snooze ? "snoozed" : "awake");
  const due = wall(todo.due);
  return (
    <View style={local.actions}>
      <View style={[styles.wrap, styles.inset, local.actionRow]}>
        <Action
          icon="check"
          main
          label={todo.awaiting ? t.todos.completeConfirm : t.todos.complete}
          onPress={() => void toggle(desk.todos, todo, at)}
        />
        <Action
          icon="calendar"
          label={t.todos.reschedule}
          open={open === "due"}
          onPress={() => show(open === "due" ? null : "due")}
        />
        <Action
          icon="clock"
          label={t.todos.later}
          open={open === "snooze"}
          onPress={() => show(open === "snooze" ? null : "snooze")}
        />
      </View>
      {open === "due" && (
        <WhenPicker
          key="due"
          now={now}
          choices={dueChoices(now)}
          value={due && (todo.dueHasTime && due.time ? `${due.day}T${due.time}` : due.day)}
          first={today}
          clear={todo.due ? t.todos.clearDue : null}
          onPick={(v) => setDue(v && onDay(v, todo.due, todo.dueHasTime, now))}
          onDay={(day) => setDue(onDay(day, todo.due, todo.dueHasTime, now))}
        />
      )}
      {open === "snooze" && (
        <WhenPicker
          key="snooze"
          now={now}
          choices={snoozeChoices(now)}
          value={isSnoozed(todo, now) ? (todo.snooze?.slice(0, 16) ?? null) : null}
          first={addDays(today, 1)}
          clear={isSnoozed(todo, now) ? t.todos.clearSnooze : null}
          onPick={setSnooze}
          onDay={(day) => setSnooze(morningOf(day))}
        />
      )}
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
            { backgroundColor: pressed ? c.pill : c.card, boxShadow: c.cardShadow },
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
  return (
    <ThreadPage active={active}>
      <Header title={t.todos.title} onBack={nav.back} />
      <ScrollView
        style={styles.fill}
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={[styles.content, { paddingBottom: talks ? 20 : insets.bottom + 24 }]}
        refreshControl={
          <RefreshControl
            refreshing={refreshing}
            onRefresh={refresh}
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
        {!data && !failed && <ActivityIndicator color={c.brand} style={styles.loading} />}
        {data && !todo && <Note>{t.todos.missing}</Note>}
        {todo && (
          <>
            <Title desk={desk} todo={todo} now={now} />
            {canSend && <Actions desk={desk} todo={todo} now={now} at={at} />}
            {notice}
            {link && (
              <TaskRow todo={todo} link={link} onOpen={() => openTask(link.taskId)} />
            )}
            <Reading todo={todo} hasTask={link !== undefined} />
          </>
        )}
      </ScrollView>
      {todo && talks && <Give desk={desk} todo={todo} onStarted={(id) => watching.current && openTask(id)} />}
    </ThreadPage>
  );
}

const local = StyleSheet.create({
  actions: { gap: 12 },
  actionRow: { rowGap: 8 },
  action: { minHeight: 36, paddingLeft: 12, paddingRight: 14, borderRadius: 18, borderWidth: 1, gap: 6 },
  task: { minHeight: 44, paddingHorizontal: 14, gap: 10 },
});
