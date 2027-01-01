import { useMemo, useState, type ComponentProps, type ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import Animated, { FadeIn, FadeOut, LinearTransition } from "react-native-reanimated";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { Bones } from "../../Bones";
import { useNow, useSettled, type Inbox } from "../../hooks";
import { t, toolTitle } from "../../i18n";
import { Icon, Spinner, TimeRing } from "../../Icons";
import { MAIN } from "../../logic/chat.ts";
import {
  homeKey,
  homeView,
  type ActiveItem,
  type HomeData,
  type PinnableHomeItem,
  type SettledItem,
  type SnoozedItem,
} from "../../logic/home.ts";
import {
  cardOutcome,
  finishedTime,
  type CardOutcome,
  type Card as TaskCard,
  type Permission,
  type Snapshot,
} from "../../logic/model.ts";
import type { PinStore } from "../../logic/pinStore.ts";
import { clock, secondsLeft } from "../../logic/time.ts";
import type { TodoStore } from "../../logic/todoStore.ts";
import { plain } from "../../logic/todoText.ts";
import { Mark } from "../../Mark";
import { routeKey, type Route } from "../../nav";
import { Screen } from "../../Screen";
import { Sheet } from "../../Sheet";
import { useTheme } from "../../theme";
import { Card, Dot, ItemCard, Label, Link, Note, Press, Txt, styles } from "../../ui";
import { usePinned } from "../../usePins";
import { useTodoState } from "../../useTodos";
import { DueText, SnoozeText } from "../todos/parts";
import { DOCK } from "./Dock";
import { WorkspaceTag, colorOf } from "./WorkspaceTag";

interface PinMenuTarget {
  title: string;
  pinKey: string;
  pinAliases: readonly string[];
  pinned: boolean;
}

function titleOf(item: PinnableHomeItem): string {
  switch (item.kind) {
    case "plan":
    case "workingCard":
      return item.card.title || t.common.untitled;
    case "choice":
    case "workingChat":
      return item.topic.id === MAIN ? t.chat.title : item.topic.title || t.chat.newTopic;
    case "handoff":
      return (item.handoff.kind === "todo" ? plain(item.handoff.todo.shownText) : item.handoff.card.title) || t.common.untitled;
  }
}

function PermissionCard({
  permission,
  data,
  now,
  selected,
  onOpen,
}: {
  permission: Permission;
  data: Snapshot;
  now: number;
  selected: boolean;
  onOpen: () => void;
}) {
  const c = useTheme();
  const showWorkspace = Boolean(permission.domain) && permission.domain !== "all";
  const color = showWorkspace ? colorOf(data, permission.domain) : c.brand;
  const age = t.home.left(clock(secondsLeft(permission.deadline, now)));
  return (
    <ItemCard selected={selected} color={color} onPress={onOpen}>
      <View style={local.tile}>
        <TimeRing seconds={secondsLeft(permission.deadline, now)} size={36} />
        <View style={[StyleSheet.absoluteFill, local.inRing]}>
          <Icon name="key" size={16} color={c.brandInk} />
        </View>
      </View>
      <View style={styles.itemBody}>
        <Txt size="heading" medium lines={2}>
          {toolTitle(permission.tool)}
        </Txt>
        <Txt tone="inkSoft" lines={1} mono>
          {permission.input}
        </Txt>
        <View style={styles.wrap}>
          {showWorkspace && <WorkspaceTag data={data} id={permission.domain} />}
          <Txt size="small" tone="inkMuted" style={styles.digits}>
            {age}
          </Txt>
        </View>
      </View>
      <Icon name="next" size={16} color={c.strong} />
    </ItemCard>
  );
}

function BadgeIcon({ icon, color, back }: { icon: ComponentProps<typeof Icon>["name"]; color: string; back: string }) {
  return (
    <View style={[local.badge, { backgroundColor: back }]}>
      <Icon name={icon} size={13} color={color} />
    </View>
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
function Row({
  face,
  first,
  inline,
  selected,
  onOpen,
  onLongPress,
  trail,
  children,
}: {
  face: ReactNode;
  first?: boolean;
  inline?: boolean;
  selected?: boolean;
  onOpen: () => void;
  onLongPress?: () => void;
  trail?: ReactNode;
  children: ReactNode;
}) {
  const c = useTheme();
  return (
    <Press flat selected={selected} onPress={onOpen} onLongPress={onLongPress}>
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
            {trail ? (
              <View style={local.rowSplit}>
                <View style={local.rowMain}>{children}</View>
                <View style={local.rowTrail}>{trail}</View>
              </View>
            ) : (
              children
            )}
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

function PinnableRow({
  item,
  data,
  now,
  first,
  selected,
  pinned,
  onOpen,
  onLongPress,
}: {
  item: PinnableHomeItem;
  data: Snapshot;
  now: number;
  first: boolean;
  selected: boolean;
  pinned?: boolean;
  onOpen: () => void;
  onLongPress: () => void;
}) {
  const c = useTheme();
  const pinMark = pinned ? <Icon name="pin" size={13} color={c.inkMuted} /> : null;
  const title = titleOf(item);
  switch (item.kind) {
    case "plan": {
      const showWorkspace = Boolean(item.card.domain) && item.card.domain !== "all";
      return (
        <Row
          face={<BadgeIcon icon="plan" color={c.amberDot} back={`${c.amberDot}1c`} />}
          first={first}
          selected={selected}
          onOpen={onOpen}
          onLongPress={onLongPress}
          trail={pinMark}
        >
          <Txt medium lines={2}>
            {title}
          </Txt>
          <View style={styles.wrap}>
            <Txt size="small" medium tone="amber">
              {t.state.planReady}
            </Txt>
            {showWorkspace && <WorkspaceTag data={data} id={item.card.domain} />}
            {item.returnedAt > 0 && (
              <Txt size="small" tone="inkMuted" style={styles.digits}>
                {t.age(now - item.returnedAt)}
              </Txt>
            )}
          </View>
        </Row>
      );
    }
    case "choice": {
      const showWorkspace = Boolean(item.topic.domain) && item.topic.domain !== "all";
      return (
        <Row
          face={<BadgeIcon icon="chat" color={c.brand} back={`${c.brand}1c`} />}
          first={first}
          selected={selected}
          onOpen={onOpen}
          onLongPress={onLongPress}
          trail={pinMark}
        >
          <Txt medium lines={2}>
            {title}
          </Txt>
          <View style={styles.wrap}>
            <Txt size="small" medium tone="brandInk">
              {t.home.choiceWaiting}
            </Txt>
            {showWorkspace && <WorkspaceTag data={data} id={item.topic.domain} />}
            {item.returnedAt > 0 && (
              <Txt size="small" tone="inkMuted" style={styles.digits}>
                {t.age(now - item.returnedAt)}
              </Txt>
            )}
          </View>
        </Row>
      );
    }
    case "handoff": {
      const { handoff } = item;
      const domain = handoff.kind === "todo" ? handoff.todo.domain : handoff.card.domain;
      return (
        <Row
          face={<OutcomeBadge outcome={handoff.failed ? "failed" : "completed"} />}
          first={first}
          selected={selected}
          onOpen={onOpen}
          onLongPress={onLongPress}
          trail={pinMark}
        >
          <Txt medium lines={2}>
            {title}
          </Txt>
          {handoff.card && <Outcome card={handoff.card} failed={handoff.failed} />}
          <View style={styles.wrap}>
            {handoff.kind === "todo" && <DueText todo={handoff.todo} now={now} />}
            <WorkspaceTag data={data} id={domain} />
            {item.returnedAt > 0 && (
              <Txt size="small" tone="inkMuted" style={styles.digits}>
                {t.age(now - item.returnedAt)}
              </Txt>
            )}
          </View>
        </Row>
      );
    }
    case "workingChat":
    case "workingCard": {
      const domain = item.kind === "workingChat" ? item.topic.domain : item.card.domain;
      const showWorkspace = Boolean(domain) && domain !== "all";
      return (
        <Row
          face={<Spinner size={20} />}
          first={first}
          selected={selected}
          onOpen={onOpen}
          onLongPress={onLongPress}
          trail={pinMark}
        >
          <Txt lines={2}>{title}</Txt>
          {(showWorkspace || item.activeAt > 0) && (
            <View style={styles.wrap}>
              {showWorkspace && <WorkspaceTag data={data} id={domain} />}
              {item.activeAt > 0 && (
                <Txt size="small" tone="inkMuted" style={styles.digits}>
                  {t.age(now - item.activeAt)}
                </Txt>
              )}
            </View>
          )}
        </Row>
      );
    }
  }
}

function SnoozedRow({
  item,
  data,
  now,
  first,
  selected,
  onOpen,
}: {
  item: SnoozedItem;
  data: Snapshot;
  now: number;
  first: boolean;
  selected: boolean;
  onOpen: () => void;
}) {
  const c = useTheme();
  return (
    <Row
      face={<BadgeIcon icon="clock" color={c.inkMuted} back={c.well} />}
      first={first}
      selected={selected}
      onOpen={onOpen}
    >
      <Txt lines={2}>{plain(item.todo.shownText) || t.common.untitled}</Txt>
      <View style={styles.wrap}>
        <SnoozeText todo={item.todo} now={now} />
        <DueText todo={item.todo} now={now} />
        <WorkspaceTag data={data} id={item.todo.domain} />
      </View>
    </Row>
  );
}

function SettledRow({
  item,
  data,
  now,
  first,
  selected,
  onOpen,
}: {
  item: SettledItem;
  data: Snapshot;
  now: number;
  first: boolean;
  selected: boolean;
  onOpen: () => void;
}) {
  const outcome: CardOutcome =
    item.kind === "card" ? cardOutcome(item.card) : item.failed ? "failed" : "completed";
  const title =
    item.kind === "card"
      ? item.card.title || t.common.untitled
      : plain(item.todo.shownText) || t.common.untitled;
  const domain = item.kind === "card" ? item.card.domain : item.todo.domain;
  return (
    <Row
      face={<OutcomeBadge outcome={outcome} />}
      first={first}
      selected={selected}
      onOpen={onOpen}
    >
      <Txt lines={1}>{title}</Txt>
      <View style={styles.wrap}>
        {item.dismissed && (
          <Txt size="small" tone="inkMuted">
            {t.home.dismissed}
          </Txt>
        )}
        <WorkspaceTag data={data} id={domain} />
        {item.settledAt > 0 && (
          <Txt size="small" tone="inkMuted" style={styles.digits}>
            {t.age(now - item.settledAt)}
          </Txt>
        )}
      </View>
    </Row>
  );
}

function CollapsibleLabel({
  title,
  count,
  open,
  onToggle,
  action,
}: {
  title: string;
  count: number;
  open: boolean;
  onToggle: () => void;
  action?: ReactNode;
}) {
  const c = useTheme();
  return (
    <View style={styles.label}>
      <Pressable
        accessibilityRole="button"
        accessibilityState={{ expanded: open }}
        accessibilityLabel={open ? t.home.collapseSection(title) : t.home.expandSection(title)}
        onPress={() => {
          native.haptic("step");
          onToggle();
        }}
        hitSlop={{ top: 10, bottom: 10, left: 8, right: 16 }}
        style={local.toggleHead}
      >
        <Icon name={open ? "down" : "next"} size={14} color={c.inkMuted} />
        <Txt size="small" tone="inkMuted" medium>
          {title}
        </Txt>
        <Txt size="small" tone="inkMuted" style={styles.digits}>
          {count}
        </Txt>
      </Pressable>
      <View style={styles.fill} />
      {action}
    </View>
  );
}

/** What waits for the owner, what runs, what is snoozed and what has settled. */
export function WaitingTab({
  inbox,
  todos,
  pins,
  computer,
  covered,
  selected,
  onOpen,
}: {
  inbox: Inbox;
  todos: TodoStore;
  pins: PinStore;
  computer: ReactNode;
  covered: boolean;
  selected: string | null;
  onOpen: (r: Route) => void;
}): ReactNode {
  const c = useTheme();
  const todoState = useTodoState(todos);
  const pinned = usePinned(pins);
  const latest = useMemo<HomeData | null>(
    () => inbox.data && { inbox: inbox.data, todos: todoState.data, dismissed: todoState.dismissed, pinned },
    [inbox.data, todoState.data, todoState.dismissed, pinned],
  );
  const home = useSettled(latest, covered, homeKey);
  const data = home?.inbox;
  const failed = inbox.failed || todoState.failed;
  const [refreshing, setRefreshing] = useState(false);
  const [workingOpen, setWorkingOpen] = useState(true);
  const [snoozedOpen, setSnoozedOpen] = useState(false);
  const [settledOpen, setSettledOpen] = useState(false);
  const [pinMenu, setPinMenu] = useState<PinMenuTarget | null>(null);
  const now = useNow(data?.permissions.length ? 1000 : 30_000);
  const view = useMemo(() => home && homeView(home, now), [home, now]);
  const reload = () => Promise.all([inbox.reload(), todos.reload()]);
  const refresh = () => {
    setRefreshing(true);
    void reload().finally(() => setRefreshing(false));
  };

  const openPinMenu = (item: PinnableHomeItem, isPinned: boolean) => {
    native.haptic("hold");
    setPinMenu({
      title: titleOf(item),
      pinKey: item.pinKey,
      pinAliases: item.pinAliases,
      pinned: isPinned,
    });
  };
  const closePinMenu = () => setPinMenu(null);
  const runTogglePin = () => {
    if (!pinMenu) return;
    pins.toggle(pinMenu.pinKey, pinMenu.pinAliases);
    native.haptic("tick");
    setPinMenu(null);
  };

  const permissions = view
    ? view.active.filter((item): item is Extract<ActiveItem, { kind: "permission" }> => item.kind === "permission")
    : [];
  const otherActive = view
    ? view.active.filter((item): item is Exclude<ActiveItem, { kind: "permission" }> => item.kind !== "permission")
    : [];

  // Only said when it is known: nothing may be missing from what was loaded.
  const nothingWaits = view?.waiting === 0 && home?.todos !== null && !failed;
  const nothingElse =
    (view?.pinned.length ?? 0) === 0
    && (view?.working.length ?? 0) === 0
    && (view?.snoozed.length ?? 0) === 0
    && !view?.hasHistory;

  return (
    <>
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

        {data && view && view.pinned.length > 0 && (
          <Animated.View layout={MOVE} style={local.group}>
            <Label count={view.pinned.length}>{t.home.pinned}</Label>
            <Card>
              {view.pinned.map((item, i) => (
                <PinnableRow
                  key={item.key}
                  item={item}
                  data={data}
                  now={now}
                  first={i === 0}
                  selected={selected === routeKey(item.route)}
                  pinned
                  onOpen={() => onOpen(item.route)}
                  onLongPress={() => openPinMenu(item, true)}
                />
              ))}
            </Card>
          </Animated.View>
        )}

        {data && view && view.active.length > 0 && (
          <Animated.View layout={MOVE} style={local.group}>
            <Label count={view.active.length}>{t.home.active}</Label>
            {permissions.length > 0 && (
              <View style={styles.stack}>
                {permissions.map((item) => (
                  <Animated.View
                    key={item.key}
                    entering={FadeIn.duration(220)}
                    exiting={FadeOut.duration(160)}
                    layout={MOVE}
                  >
                    <PermissionCard
                      permission={item.permission}
                      data={data}
                      now={now}
                      selected={selected === routeKey(item.route)}
                      onOpen={() => onOpen(item.route)}
                    />
                  </Animated.View>
                ))}
              </View>
            )}
            {otherActive.length > 0 && (
              <Card>
                {otherActive.map((item, i) => (
                  <PinnableRow
                    key={item.key}
                    item={item}
                    data={data}
                    now={now}
                    first={i === 0}
                    selected={selected === routeKey(item.route)}
                    onOpen={() => onOpen(item.route)}
                    onLongPress={() => openPinMenu(item, false)}
                  />
                ))}
              </Card>
            )}
          </Animated.View>
        )}

        {nothingWaits && (
          <Animated.View entering={FadeIn.duration(300)} style={[local.empty, nothingElse && local.emptyAlone]}>
            <Mark size={nothingElse ? 104 : 72} happy />
            <Txt size="heading" tone="inkSoft" medium>
              {t.home.empty}
            </Txt>
          </Animated.View>
        )}

        {data && view && view.working.length > 0 && (
          <Animated.View layout={MOVE} style={local.group}>
            <CollapsibleLabel
              title={t.home.working}
              count={view.working.length}
              open={workingOpen}
              onToggle={() => setWorkingOpen((v) => !v)}
            />
            {workingOpen && (
              <Card>
                {view.working.map((item, i) => (
                  <PinnableRow
                    key={item.key}
                    item={item}
                    data={data}
                    now={now}
                    first={i === 0}
                    selected={selected === routeKey(item.route)}
                    onOpen={() => onOpen(item.route)}
                    onLongPress={() => openPinMenu(item, false)}
                  />
                ))}
              </Card>
            )}
          </Animated.View>
        )}

        {data && view && view.snoozed.length > 0 && (
          <Animated.View layout={MOVE} style={local.group}>
            <CollapsibleLabel
              title={t.home.snoozed}
              count={view.snoozed.length}
              open={snoozedOpen}
              onToggle={() => setSnoozedOpen((v) => !v)}
            />
            {snoozedOpen && (
              <Card>
                {view.snoozed.map((item, i) => (
                  <SnoozedRow
                    key={item.key}
                    item={item}
                    data={data}
                    now={now}
                    first={i === 0}
                    selected={selected === routeKey(item.route)}
                    onOpen={() => onOpen(item.route)}
                  />
                ))}
              </Card>
            )}
          </Animated.View>
        )}

        {data && view?.hasHistory && (
          <Animated.View layout={MOVE} style={local.group}>
            {view.settled.length > 0 ? (
              <CollapsibleLabel
                title={t.home.settled}
                count={view.settledTotal}
                open={settledOpen}
                onToggle={() => setSettledOpen((v) => !v)}
                action={<More label={t.home.allHistory} onPress={() => onOpen({ kind: "taskHistory" })} />}
              />
            ) : (
              <Label action={<More label={t.home.allHistory} onPress={() => onOpen({ kind: "taskHistory" })} />}>
                {t.home.settled}
              </Label>
            )}
            {settledOpen && view.settled.length > 0 && (
              <Card>
                {view.settled.map((item, i) => (
                  <SettledRow
                    key={item.key}
                    item={item}
                    data={data}
                    now={now}
                    first={i === 0}
                    selected={selected === routeKey(item.route)}
                    onOpen={() => onOpen(item.route)}
                  />
                ))}
                {view.settledTotal > view.settled.length && (
                  <Press flat onPress={() => onOpen({ kind: "taskHistory" })}>
                    {(pressed) => (
                      <View
                        style={[
                          local.historyFooter,
                          { borderTopColor: c.line },
                          pressed && { backgroundColor: c.held },
                        ]}
                      >
                        <Txt size="small" medium tone="brandInk">
                          {t.home.viewAllHistory}
                        </Txt>
                        <Icon name="next" size={14} color={c.brandInk} />
                      </View>
                    )}
                  </Press>
                )}
              </Card>
            )}
          </Animated.View>
        )}
      </Screen>

      <Sheet open={pinMenu !== null} onClose={closePinMenu} title={pinMenu?.title}>
        {pinMenu && (
          <Card>
            <Press flat onPress={runTogglePin}>
              {(pressed) => (
                <View style={[local.menuRow, pressed && { backgroundColor: c.held }]}>
                  <Icon name="pin" size={18} color={c.brandInk} />
                  <Txt medium>{pinMenu.pinned ? t.home.unpin : t.home.pin}</Txt>
                </View>
              )}
            </Press>
          </Card>
        )}
      </Sheet>
    </>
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
  toggleHead: { flexDirection: "row", alignItems: "center", gap: 6, minHeight: 24 },
  row: { flexDirection: "row", paddingLeft: 14, gap: 11 },
  // As high as the first line of the text next to it.
  face: { height: 42, justifyContent: "center" },
  rowBody: { flex: 1, minHeight: 42, justifyContent: "center", gap: 1, paddingVertical: 9, paddingRight: 14 },
  rowSplit: { flexDirection: "row", alignItems: "center", gap: 8 },
  rowMain: { flex: 1, gap: 1 },
  rowTrail: { alignItems: "center", justifyContent: "center" },
  badge: { width: 22, height: 22, borderRadius: 11, alignItems: "center", justifyContent: "center" },
  files: { flexDirection: "row", alignItems: "center", gap: 3 },
  more: { flexDirection: "row", alignItems: "center", gap: 2 },
  historyFooter: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: 4,
    paddingVertical: 11,
    borderTopWidth: StyleSheet.hairlineWidth,
  },
  menuRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    paddingHorizontal: 16,
    paddingVertical: 14,
  },
});
