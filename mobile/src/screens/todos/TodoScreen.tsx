import { useEffect, useMemo, useRef, useState, useSyncExternalStore, type ComponentProps, type ReactNode } from "react";
import { RefreshControl, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { loadOutbox } from "../../api";
import { Bones } from "../../Bones";
import { useNow } from "../../hooks";
import { t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import type { OutboxDraft } from "../../logic/drafts.ts";
import type { Picked } from "../../logic/engine.ts";
import { cardParts } from "../../logic/todoCard.ts";
import type { Failure } from "../../logic/todoStore.ts";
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
  type MergeHint,
  type Todo,
} from "../../logic/todos.ts";
import { stamp } from "../../logic/time.ts";
import { moment } from "../../logic/todoTime.ts";
import { routeKey, type Desk, type Route } from "../../nav";
import { BAR, TopBar } from "../../Screen";
import { SpreadButton } from "../../Spread";
import { useTheme } from "../../theme";
import { Card, Dot, Link, Note, Press, Section, Txt, styles } from "../../ui";
import { useTodoState } from "../../useTodos";
import { useAddFiles } from "../chat/AddFiles";
import { Composer } from "../chat/Composer";
import { DraftBox } from "../chat/DraftBox";
import { ModelPicker } from "../chat/ModelPicker";
import { ThreadPage } from "../chat/Thread";
import { WorkspaceTag } from "../home/WorkspaceTag";
import { DueText, PriorityMark, Rich, SnoozeText, taskState, useNoticeLine } from "./parts";
import { Reading } from "./Reading";
import { TodoCardView, useTodoCard } from "./TodoCardView";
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

function Actions({
  desk,
  todo,
  now,
  at,
}: {
  desk: Desk;
  todo: Todo;
  now: number;
  at: string;
}) {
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
    <View style={local.actionsWrap}>
      <View style={local.actions}>
        <Action icon="check" main label={t.todos.complete} onPress={flip} />
        <Action icon="calendar" label={t.todos.reschedule} onPress={() => setAsked({ what: "due", todo })} />
        <Action icon="clock" label={t.todos.later} onPress={() => setAsked({ what: "snooze", todo })} />
      </View>
      <WhenSheet asked={asked} todos={desk.todos} now={now} at={at} onClose={() => setAsked(null)} />
    </View>
  );
}

/** Zeno's task on this to-do; the conversation is on its own screen. `onMoveBack`: its result can be put aside. */
function TaskRow({ todo, link, onOpen, onMoveBack }: {
  todo: Todo;
  link: TaskLink;
  onOpen: () => void;
  onMoveBack?: () => void;
}) {
  const c = useTheme();
  const failed = hasFailed(link);
  return (
    <Card>
      <View style={local.task}>
        <Press flat onPress={onOpen} style={styles.fill}>
          {(pressed) => (
            <View style={[styles.line, local.taskPart, pressed && { backgroundColor: c.held }]}>
              {phaseOf(todo, link) === "running" ? <Spinner size={16} /> : <Dot color={failed ? c.danger : c.ai} />}
              <Txt size="small" tone="inkMuted">
                {t.todos.task}
              </Txt>
              <Txt size="small" medium lines={1} tone={failed ? "danger" : "ink"} style={styles.shrink}>
                {taskState(link)}
              </Txt>
              <Icon name="next" size={16} color={c.inkMuted} />
            </View>
          )}
        </Press>
        {onMoveBack && (
          <>
            <View style={[local.taskSplit, { backgroundColor: c.line }]} />
            <Press flat onPress={onMoveBack}>
              {(pressed) => (
                <View style={[styles.line, local.taskPart, pressed && { backgroundColor: c.held }]}>
                  <Icon name="undo" size={16} color={c.inkSoft} />
                  <Txt size="small" medium lines={1} tone="inkSoft">
                    {t.todos.moveToTodos}
                  </Txt>
                </View>
              )}
            </Press>
          </>
        )}
      </View>
    </Card>
  );
}

/** Gives the to-do to Zeno; the id of the task once it has started. */
async function begin({ todos, inbox }: Desk, todo: Todo, what: string | { cardAction: string }): Promise<string | null> {
  native.haptic("tick");
  const started = await todos.start(todo, what);
  native.haptic(started ? "success" : "failure");
  if (!started) return null;
  const card = started.card && parseCard(started.card);
  inbox.apply({ outcome: "started", card: card ?? undefined });
  return started.id;
}

function StartProblem({ failure }: { failure: Failure }) {
  const text = t.todos.problem[failure.problem];
  return (
    <Note tone={failure.problem === "starting" ? "plain" : "amber"}>
      {failure.detail ? `${text}\n${failure.detail}` : text}
    </Note>
  );
}

/** Hands the to-do to Zeno and opens the task once it has started. */
function Give({ desk, todo, onStarted }: { desk: Desk; todo: Todo; onStarted: (id: string) => void }) {
  const { todos } = desk;
  const key = todoKey(todo);
  const start = useTodoState(todos).starts[key];
  const [text, setText] = useState(() => todos.unsent.get(key) ?? "");
  // How it ended, also when the screen was closed and opened again meanwhile.
  useEffect(() => setText(todos.unsent.get(key) ?? ""), [todos, key, start]);
  const [picked, setPicked] = useState(() => todos.picked.get(key));
  const pickModel = (next: Picked) => {
    todos.picked.set(key, next);
    setPicked(next);
  };
  const type = (next: string) => {
    todos.unsent.set(key, next);
    setText(next);
    todos.clearStart(key);
  };
  const tray = todos.trayOf(key);
  const files = useSyncExternalStore(tray.subscribe, tray.read);
  const adder = useAddFiles(tray, files);
  const hasFiles = files.items.length > 0;
  const send = async () => {
    const message = text.trim();
    if (!tray.canSend || (!message && !hasFiles)) return;
    const id = await begin(desk, todo, message);
    if (id) onStarted(id);
  };
  const sending = start === null;
  return (
    <Composer
      text={text}
      onText={type}
      placeholder={t.todos.give}
      running={false}
      sending={sending}
      ready={hasFiles}
      held={!tray.canSend}
      onSend={() => void send()}
      blocked={desk.canSend ? null : t.task.viewOnly}
      left={adder.left}
      inside={adder.inside}
      model={<ModelPicker answers="tasks" current={null} picked={picked} onPick={pickModel} disabled={sending} />}
    >
      {sending && (
        <View accessibilityLiveRegion="polite" style={[styles.line, styles.inset]}>
          <Spinner />
          <Txt tone="inkSoft">{t.common.starting}</Txt>
        </View>
      )}
      {start && <StartProblem failure={start} />}
      {adder.above}
    </Composer>
  );
}

/** Local merge watch card: shows merged commits and offers a one-tap complete button without auto-closing. */
function MergeHintCard({
  hint,
  canDone,
  onDone,
}: {
  hint: MergeHint;
  canDone: boolean;
  onDone: () => void;
}) {
  const c = useTheme();
  return (
    <Card>
      <View style={local.mergeCard}>
        <View style={[styles.line, local.mergeHead]}>
          <Icon name="check" size={16} color={c.live} />
          <Txt size="small" medium tone="live" style={styles.shrink}>
            {hint.allMerged ? t.todos.allMerged : t.todos.partlyMerged(hint.mergedCount, hint.totalCount)}
          </Txt>
          {hint.allMerged && canDone && <Link label={t.todos.complete} onPress={onDone} />}
        </View>
        {hint.commits.map((cm) => {
          const at = moment(cm.mergedAt);
          const via = [
            t.todos.mergedInto(cm.target || hint.target),
            at === null ? "" : stamp(at),
            cm.squash ? "squash" : "",
            cm.mergeSubject,
          ]
            .filter(Boolean)
            .join(" · ");
          return (
            <View key={`${cm.repo}@${cm.sha}`} style={[styles.line, local.commitRow]}>
              {cm.merged ? <Icon name="check" size={14} color={c.live} /> : <Dot color={c.strong} size={6} />}
              <View style={styles.fill}>
                <Txt size="small">
                  {[cm.repo, cm.sha, cm.subject].filter(Boolean).join(" · ")}
                </Txt>
                <Txt size="small" tone={cm.merged ? "live" : "inkMuted"}>
                  {cm.merged ? via : t.todos.notMerged(cm.target || hint.target)}
                </Txt>
              </View>
            </View>
          );
        })}
        {hint.unresolved > 0 && (
          <Txt size="small" tone="amber">
            {t.todos.unresolved(hint.unresolved)}
          </Txt>
        )}
      </View>
    </Card>
  );
}

function TodoDrafts({
  todo,
  canEdit,
  stampKey,
  except,
}: {
  todo: Todo;
  canEdit: boolean;
  /** The draft that is shown elsewhere. */
  except?: string;
  /** Loads again when it changes. */
  stampKey: string;
}) {
  const [drafts, setDrafts] = useState<OutboxDraft[]>([]);
  useEffect(() => {
    let active = true;
    void loadOutbox(todo.domain, todo.id).then((list) => {
      if (active && list) setDrafts(list.filter((d) => d.status !== "discarded"));
    });
    return () => {
      active = false;
    };
  }, [todo.domain, todo.id, stampKey]);
  const shown = drafts.filter((d) => d.id !== except);
  if (!shown.length) return null;
  return (
    <Section label={t.todos.drafts}>
      <View style={styles.stack}>
        {shown.map((d) => (
          <DraftBox key={d.id} draft={d} canEdit={canEdit} />
        ))}
      </View>
    </Section>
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
  const { data, failed, dismissed, starts } = useTodoState(todos);
  const now = useNow(30_000);
  const [refreshing, setRefreshing] = useState(false);
  const at = routeKey(route);
  const notice = useNoticeLine(todos, at);
  const todo = data && findTodo(data, route);
  const rawLink = todo ? data?.links[todoKey(todo)] : undefined;
  const link = rawLink?.taskId ? rawLink : undefined;
  const mergeHint = todo ? data?.mergeHints?.[todoKey(todo)] : undefined;
  const talks = todo !== null && !isClosed(todo) && (!link || isOver(link));
  const canMoveBack = canSend && todo && phaseOf(todo, link, dismissed) === "finished";
  const moveBack = (of: Todo, result: TaskLink) => {
    native.haptic("tick");
    todos.moveToTodos(of, result, at);
  };
  const watching = useRef(active);
  useEffect(() => {
    watching.current = active;
    return () => {
      watching.current = false;
    };
  }, [active]);
  const [draftNonce, setDraftNonce] = useState(0);
  // Every load of the lists reads the card again: it is written in the background.
  const stamp = useMemo(() => ({ data, draftNonce }), [data, draftNonce]);
  const { card, reload: reloadCard } = useTodoCard(todo ?? null, stamp);
  const openTask = (id: string) => nav.push({ kind: "card", id });
  const start = todo ? starts[todoKey(todo)] : undefined;
  const startAction = async (of: Todo, cardAction: string) => {
    const id = await begin(desk, of, { cardAction });
    reloadCard();
    if (id && watching.current) openTask(id);
  };
  const refresh = () => {
    setRefreshing(true);
    setDraftNonce((n) => n + 1);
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
              {mergeHint && !isClosed(todo) && (
                <MergeHintCard
                  hint={mergeHint}
                  canDone={canSend}
                  onDone={() => {
                    native.haptic("success");
                    void toggle(todos, todo, at);
                  }}
                />
              )}
              {canSend && <Actions desk={desk} todo={todo} now={now} at={at} />}
              {notice}
              {card && (
                <TodoCardView
                  key={todoKey(todo)}
                  card={card}
                  now={now}
                  canSend={canSend}
                  running={phaseOf(todo, link) === "running"}
                  busy={start === null}
                  problem={start && !talks ? <StartProblem failure={start} /> : null}
                  onAction={(id) => startAction(todo, id)}
                />
              )}
              <TodoDrafts
                todo={todo}
                canEdit={canSend}
                stampKey={`${draftNonce}|${rawLink?.openDraftCount ?? 0}`}
                except={card && cardParts(card).reply ? card.draft?.id : undefined}
              />
              {link && (
                <TaskRow
                  todo={todo}
                  link={link}
                  onOpen={() => openTask(link.taskId)}
                  onMoveBack={canMoveBack ? () => moveBack(todo, link) : undefined}
                />
              )}
              <Reading todo={todo} hasTask={link !== undefined} folded={card !== null} />
            </>
          )}
        </ScrollView>
      )}
    </ThreadPage>
  );
}

const local = StyleSheet.create({
  page: { paddingHorizontal: 16, gap: 12 },
  actionsWrap: { gap: 8, width: "100%", maxWidth: 420 },
  actions: { flexDirection: "row", gap: 8, width: "100%", maxWidth: 420 },
  mergeCard: { padding: 14, gap: 10 },
  mergeHead: { gap: 8 },
  commitRow: { gap: 8, alignItems: "flex-start" },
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
  task: { flexDirection: "row", alignItems: "center" },
  taskPart: { minHeight: 46, paddingHorizontal: 14 },
  taskSplit: { width: StyleSheet.hairlineWidth, height: 20 },
});
