import { useMemo, useState, type ComponentProps, type ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import Animated, { FadeIn, FadeOut, LinearTransition } from "react-native-reanimated";
import { Bones } from "../../Bones";
import { useNow, useSettled, type Inbox } from "../../hooks";
import { t, toolTitle } from "../../i18n";
import { Icon, Spinner, TimeRing } from "../../Icons";
import { MAIN } from "../../logic/chat.ts";
import { handoffTarget, homeKey, homeView, targetOf, type Handoff, type HomeData } from "../../logic/home.ts";
import {
  cardOutcome,
  finishedTime,
  type CardOutcome,
  type Card as TaskCard,
  type Item,
  type Snapshot,
} from "../../logic/model.ts";
import { clock, secondsLeft } from "../../logic/time.ts";
import type { TodoStore } from "../../logic/todoStore.ts";
import { plain } from "../../logic/todoText.ts";
import { Mark } from "../../Mark";
import { routeKey, type Route } from "../../nav";
import { Screen } from "../../Screen";
import { useTheme } from "../../theme";
import { Card, Dot, ItemCard, Label, Link, Note, Press, Txt, styles } from "../../ui";
import { useTodoState } from "../../useTodos";
import { DueText } from "../todos/parts";
import { DOCK } from "./Dock";
import { WorkspaceTag, colorOf } from "./WorkspaceTag";

/** What a line in the list needs, whatever kind of item it stands for. */
function lineOf(item: Item): { head: string; domain: string } {
  switch (item.kind) {
    case "permission":
      return { head: toolTitle(item.permission.tool), domain: item.permission.domain };
    case "card":
      return { head: item.card.title || t.common.untitled, domain: item.card.domain };
    case "topic":
      return {
        head: item.topic.id === MAIN ? t.chat.title : item.topic.title || t.chat.newTopic,
        domain: item.topic.domain,
      };
  }
}

/** The time left to answer a permission request, the age of anything else. */
function timeText(item: Item, now: number): string {
  switch (item.kind) {
    case "permission":
      return t.home.left(clock(secondsLeft(item.permission.deadline, now)));
    case "card":
      return t.age(now - item.card.createdAt);
    case "topic":
      return item.topic.updatedAt > 0 ? t.age(now - item.topic.updatedAt) : "";
  }
}

/** The kind of a thing, in its colour. */
function Tile({ icon, color }: { icon: ComponentProps<typeof Icon>["name"]; color: string }) {
  return (
    <View style={[local.tile, { backgroundColor: `${color}1c` }]}>
      <Icon name={icon} size={19} color={color} />
    </View>
  );
}

function Line({ item, data, now, selected, onOpen }: {
  item: Item;
  data: Snapshot;
  now: number;
  selected: boolean;
  onOpen: () => void;
}) {
  const c = useTheme();
  const { head, domain } = lineOf(item);
  const showWorkspace = Boolean(domain) && domain !== "all";
  const color = showWorkspace ? colorOf(data, domain) : c.brand;
  const age = timeText(item, now);
  return (
    <ItemCard selected={selected} color={color} onPress={onOpen}>
      {item.kind === "permission" ? (
        <View style={local.tile}>
          <TimeRing seconds={secondsLeft(item.permission.deadline, now)} size={36} />
          <View style={[StyleSheet.absoluteFill, local.inRing]}>
            <Icon name="key" size={16} color={c.brandInk} />
          </View>
        </View>
      ) : item.kind === "topic" ? (
        <Tile icon="chat" color={c.brand} />
      ) : (
        <Tile icon="plan" color={c.amberDot} />
      )}
      <View style={styles.itemBody}>
        <Txt size="heading" medium lines={2}>
          {head}
        </Txt>
        {item.kind === "permission" && (
          <Txt tone="inkSoft" lines={1} mono>
            {item.permission.input}
          </Txt>
        )}
        <View style={styles.wrap}>
          {showWorkspace && <WorkspaceTag data={data} id={domain} />}
          {item.kind === "card" && (
            <Txt size="small" medium tone="amber">
              {t.state.planReady}
            </Txt>
          )}
          {item.kind === "topic" && (
            <Txt size="small" medium tone="brandInk">
              {t.home.choiceWaiting}
            </Txt>
          )}
          {Boolean(age) && (
            <Txt size="small" tone="inkMuted" style={styles.digits}>
              {age}
            </Txt>
          )}
        </View>
      </View>
      <Icon name="next" size={16} color={c.strong} />
    </ItemCard>
  );
}

function OutcomeBadge({ outcome }: { outcome: CardOutcome }) {
  const c = useTheme();
  const look = {
    completed: { back: `${c.done}1c`, face: <Icon name="check" size={14} color={c.done} /> },
    failed: { back: c.dangerTint, face: <Icon name="warn" size={14} color={c.danger} /> },
    cancelled: { back: c.well, face: <Dot color={c.inkMuted} size={7} /> },
  }[outcome];
  return (
    <View accessibilityLabel={t.state.session[outcome]} style={[local.badge, { backgroundColor: look.back }]}>
      {look.face}
    </View>
  );
}

/** What came of a task in one line, red when it failed. */
function Outcome({ card, failed }: { card: TaskCard; failed: boolean }) {
  const text = (failed && card.lastError) || card.resultSummary;
  if (!text) return null;
  return (
    <Txt size="small" tone={failed ? "danger" : "inkSoft"} lines={1}>
      {text}
    </Txt>
  );
}

/** One row of a card, with what stands for its state in front. `inline`: its parts are next to each other. */
function Row({ face, first, inline, selected, onOpen, children }: {
  face: ReactNode;
  first?: boolean;
  inline?: boolean;
  selected?: boolean;
  onOpen: () => void;
  children: ReactNode;
}) {
  const c = useTheme();
  return (
    <Press flat selected={selected} onPress={onOpen}>
      {(pressed) => (
        <View style={[local.row, (pressed || selected) && { backgroundColor: c.held }]}>
          <View style={local.face}>{face}</View>
          <View
            style={[
              local.rowBody,
              inline && styles.line,
              !first && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.line },
            ]}
          >
            {children}
          </View>
        </View>
      )}
    </Press>
  );
}

/** One ended task in the full history. */
export function FinishedRow({
  card,
  data,
  now,
  first,
  hideWorkspace,
  onOpen,
}: {
  card: TaskCard;
  data: Snapshot;
  now: number;
  first?: boolean;
  hideWorkspace?: boolean;
  onOpen: () => void;
}): ReactNode {
  const c = useTheme();
  const outcome = cardOutcome(card);
  const failed = outcome === "failed";
  const endAt = finishedTime(card);
  return (
    <Row face={<OutcomeBadge outcome={outcome} />} first={first} onOpen={onOpen}>
      <Txt medium lines={2}>
        {card.title || t.common.untitled}
      </Txt>
      <Outcome card={card} failed={failed} />
      <View style={styles.wrap}>
        {outcome !== "completed" && (
          <Txt size="small" medium={failed} tone={failed ? "danger" : "inkMuted"}>
            {t.state.session[outcome]}
          </Txt>
        )}
        {!hideWorkspace && <WorkspaceTag data={data} id={card.domain} />}
        {!card.todoId && (
          <Txt size="small" tone="inkMuted">
            {t.home.standalone}
          </Txt>
        )}
        {card.delivery.length > 0 && (
          <View style={local.files}>
            <Icon name="clip" size={12} color={c.inkMuted} />
            <Txt size="small" tone="inkMuted" style={styles.digits}>
              {t.home.files(card.delivery.length)}
            </Txt>
          </View>
        )}
        {endAt > 0 && (
          <Txt size="small" tone="inkMuted" style={styles.digits}>
            {t.age(now - endAt)}
          </Txt>
        )}
      </View>
    </Row>
  );
}

function HandoffRow({ item, data, now, first, selected, onOpen }: {
  item: Handoff;
  data: Snapshot;
  now: number;
  first: boolean;
  selected: boolean;
  onOpen: () => void;
}) {
  const title = item.kind === "todo" ? plain(item.todo.shownText) : item.card.title;
  return (
    <Row face={<OutcomeBadge outcome={item.failed ? "failed" : "completed"} />} first={first} selected={selected} onOpen={onOpen}>
      <Txt medium lines={2}>
        {title || t.common.untitled}
      </Txt>
      {item.card && <Outcome card={item.card} failed={item.failed} />}
      <View style={styles.wrap}>
        {item.kind === "todo" && <DueText todo={item.todo} now={now} />}
        <WorkspaceTag data={data} id={item.kind === "todo" ? item.todo.domain : item.card.domain} />
      </View>
    </Row>
  );
}

/** What waits for the owner, what runs, and what ended last. */
export function WaitingTab({
  inbox,
  todos,
  computer,
  covered,
  selected,
  onOpen,
}: {
  inbox: Inbox;
  todos: TodoStore;
  computer: ReactNode;
  covered: boolean;
  selected: string | null;
  onOpen: (r: Route) => void;
}): ReactNode {
  const todoState = useTodoState(todos);
  const latest = useMemo<HomeData | null>(
    () => inbox.data && { inbox: inbox.data, todos: todoState.data, dismissed: todoState.dismissed },
    [inbox.data, todoState.data, todoState.dismissed],
  );
  const home = useSettled(latest, covered, homeKey);
  const data = home?.inbox;
  const failed = inbox.failed || todoState.failed;
  const [refreshing, setRefreshing] = useState(false);
  const now = useNow(data?.permissions.length ? 1000 : 30_000);
  const view = useMemo(() => home && homeView(home, now), [home, now]);
  const reload = () => Promise.all([inbox.reload(), todos.reload()]);
  const refresh = () => {
    setRefreshing(true);
    void reload().finally(() => setRefreshing(false));
  };
  const running = view
    ? [
        ...view.topics.map((topic) => ({
          route: { kind: "chat", id: topic.id } as const,
          title: topic.id === MAIN ? t.chat.title : topic.title || t.chat.newTopic,
          domain: topic.domain,
        })),
        ...view.running.map((card) => ({
          route: { kind: "card", id: card.id } as const,
          title: card.title || t.common.untitled,
          domain: card.domain,
        })),
      ]
    : [];
  // Only said when it is known: nothing may be missing from what was loaded.
  const nothingWaits = view?.waiting === 0 && home?.todos !== null && !failed;
  const nothingElse = running.length === 0 && !view?.hasHistory;
  return (
    <Screen
      left={
        <Txt size="heading" bold lines={1}>
          {t.home.title}
        </Txt>
      }
      right={computer}
      onRefresh={refresh}
      refreshing={refreshing}
      bottom={DOCK}
    >
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void reload()} />}>
          {data ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {!data && !failed && <Bones rows={3} />}
      {data && view && view.decisions.length > 0 && (
        <View style={styles.stack}>
          {view.decisions.map((item) => {
            const route = targetOf(item);
            return (
              <Animated.View key={routeKey(route)} entering={FadeIn.duration(220)} exiting={FadeOut.duration(160)} layout={MOVE}>
                <Line item={item} data={data} now={now} selected={selected === routeKey(route)} onOpen={() => onOpen(route)} />
              </Animated.View>
            );
          })}
        </View>
      )}
      {nothingWaits && (
        <Animated.View entering={FadeIn.duration(300)} style={[local.empty, nothingElse && local.emptyAlone]}>
          <Mark size={nothingElse ? 104 : 72} happy />
          <Txt size="heading" tone="inkSoft" medium>
            {t.home.empty}
          </Txt>
        </Animated.View>
      )}
      {data && view && view.handoffs.length > 0 && (
        <Animated.View layout={MOVE} style={local.group}>
          <Label count={view.handoffs.length}>{t.todos.handoff}</Label>
          <Card>
            {view.handoffs.map((item, i) => {
              const route = handoffTarget(item);
              return (
                <HandoffRow
                  key={item.key}
                  item={item}
                  data={data}
                  now={now}
                  first={i === 0}
                  selected={selected === routeKey(route)}
                  onOpen={() => onOpen(route)}
                />
              );
            })}
          </Card>
        </Animated.View>
      )}
      {data && running.length > 0 && (
        <Animated.View layout={MOVE} style={local.group}>
          <Label count={running.length}>{t.todos.running}</Label>
          <Card>
            {running.map(({ route, title, domain }, i) => (
              <Row
                key={routeKey(route)}
                face={<Spinner size={20} />}
                first={i === 0}
                inline
                selected={selected === routeKey(route)}
                onOpen={() => onOpen(route)}
              >
                <Txt lines={2} style={styles.shrink}>
                  {title}
                </Txt>
                {Boolean(domain) && domain !== "all" && <WorkspaceTag data={data} id={domain} />}
              </Row>
            ))}
          </Card>
        </Animated.View>
      )}
      {view?.hasHistory && (
        <Animated.View layout={MOVE} style={local.group}>
          <Label action={<More label={t.home.allHistory} onPress={() => onOpen({ kind: "taskHistory" })} />}>{t.home.recent}</Label>
          {view.recent.length > 0 && (
            <Card>
              {view.recent.map((card, i) => (
                <Row
                  key={card.id}
                  face={<OutcomeBadge outcome={cardOutcome(card)} />}
                  first={i === 0}
                  inline
                  selected={selected === `card:${card.id}`}
                  onOpen={() => onOpen({ kind: "card", id: card.id })}
                >
                  <Txt lines={1} style={styles.shrink}>
                    {card.title || t.common.untitled}
                  </Txt>
                  <Txt size="small" tone="inkMuted" style={styles.digits}>
                    {t.age(now - finishedTime(card))}
                  </Txt>
                </Row>
              ))}
            </Card>
          )}
        </Animated.View>
      )}
    </Screen>
  );
}

/** Opens the rest of what a label stands above. */
function More({ label, onPress }: { label: string; onPress: () => void }) {
  const c = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={t.home.historyTitle}
      onPress={onPress}
      hitSlop={{ top: 14, bottom: 10, left: 24, right: 16 }}
      style={local.more}
    >
      <Txt size="small" medium tone="brandInk">
        {label}
      </Txt>
      <Icon name="next" size={13} color={c.brandInk} />
    </Pressable>
  );
}

const MOVE = LinearTransition.duration(260);

const local = StyleSheet.create({
  tile: { width: 36, height: 36, borderRadius: 10, borderCurve: "continuous", alignItems: "center", justifyContent: "center" },
  inRing: { alignItems: "center", justifyContent: "center" },
  empty: { alignItems: "center", gap: 14, paddingTop: 34, paddingBottom: 30 },
  emptyAlone: { gap: 20, paddingTop: 120, paddingBottom: 64 },
  group: { marginTop: 4, gap: 6 },
  row: { flexDirection: "row", paddingLeft: 14, gap: 11 },
  // As high as the first line of the text next to it.
  face: { height: 42, justifyContent: "center" },
  rowBody: { flex: 1, minHeight: 42, justifyContent: "center", gap: 1, paddingVertical: 9, paddingRight: 14 },
  badge: { width: 22, height: 22, borderRadius: 11, alignItems: "center", justifyContent: "center" },
  files: { flexDirection: "row", alignItems: "center", gap: 3 },
  more: { flexDirection: "row", alignItems: "center", gap: 2 },
});
