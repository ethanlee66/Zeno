import { useState, type ComponentProps, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import Animated, { FadeIn, FadeOut, LinearTransition } from "react-native-reanimated";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { Bones } from "../../Bones";
import { useNow, useSettled, type Inbox } from "../../hooks";
import { t, toolTitle } from "../../i18n";
import { Icon, Spinner, TimeRing } from "../../Icons";
import { MAIN } from "../../logic/chat.ts";
import {
  RECENT_FINISHED_LIMIT,
  cardOutcome,
  finishedCards,
  finishedTime,
  runningCards,
  runningTopics,
  waitingItems,
  type Card as TaskCard,
  type Item,
  type Snapshot,
} from "../../logic/model.ts";
import { clock, secondsLeft } from "../../logic/time.ts";
import { Mark } from "../../Mark";
import type { Route } from "../../nav";
import { Screen } from "../../Screen";
import { useTheme } from "../../theme";
import { Card, Dot, ItemCard, Label, Link, Note, Press, Txt, styles } from "../../ui";
import { Chip } from "../todos/WhenPicker";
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

function OutcomeBadge({ card }: { card: TaskCard }) {
  const c = useTheme();
  const outcome = cardOutcome(card);
  if (outcome === "failed") {
    return (
      <View style={[local.badge, { backgroundColor: c.dangerTint }]}>
        <Icon name="warn" size={14} color={c.danger} />
      </View>
    );
  }
  if (outcome === "cancelled") {
    return (
      <View style={[local.badge, { backgroundColor: c.well }]}>
        <Dot color={c.inkMuted} size={7} />
      </View>
    );
  }
  return (
    <View style={[local.badge, { backgroundColor: `${c.done}1c` }]}>
      <Icon name="check" size={14} color={c.done} />
    </View>
  );
}

/** One finished / failed / stopped dispatched task row, shared between home and full history. */
export function FinishedRow({
  card,
  data,
  now,
  selected,
  first,
  hideWorkspace,
  onOpen,
}: {
  card: TaskCard;
  data: Snapshot;
  now: number;
  selected?: boolean;
  first?: boolean;
  hideWorkspace?: boolean;
  onOpen: () => void;
}): ReactNode {
  const c = useTheme();
  const outcome = cardOutcome(card);
  const summary = outcome === "failed" ? (card.lastError || card.resultSummary) : card.resultSummary;
  const endAt = finishedTime(card);
  const stateLabel =
    outcome === "failed"
      ? t.state.session.failed
      : outcome === "cancelled"
        ? t.state.session.cancelled
        : t.state.session.completed;
  const stateTone = outcome === "failed" ? "danger" : outcome === "cancelled" ? "inkMuted" : "live";
  return (
    <Press flat selected={selected} onPress={onOpen}>
      {(pressed) => (
        <View style={[local.finishedCard, (pressed || selected) && { backgroundColor: c.held }]}>
          <View style={local.badgeCol}>
            <OutcomeBadge card={card} />
          </View>
          <View
            style={[
              styles.line,
              local.finishedBodyWrap,
              !first && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.line },
            ]}
          >
            <View style={styles.itemBody}>
              <Txt medium lines={2}>
                {card.title || t.common.untitled}
              </Txt>
              {Boolean(summary) && (
                <Txt size="small" tone={outcome === "failed" ? "danger" : "inkSoft"} lines={1}>
                  {summary}
                </Txt>
              )}
              <View style={styles.wrap}>
                <Txt size="small" medium={outcome === "failed"} tone={stateTone}>
                  {stateLabel}
                </Txt>
                {!hideWorkspace && <WorkspaceTag data={data} id={card.domain} />}
                {!card.todoId && (
                  <Txt size="small" tone="inkMuted">
                    {t.home.standalone}
                  </Txt>
                )}
                {card.delivery.length > 0 && (
                  <View style={local.filesTag}>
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
            </View>
            <Icon name="next" size={16} color={c.strong} />
          </View>
        </View>
      )}
    </Press>
  );
}

/** What waits for a decision, what runs, and what recently finished. */
export function WaitingTab({
  inbox,
  computer,
  covered,
  selected,
  onOpen,
}: {
  inbox: Inbox;
  computer: ReactNode;
  covered: boolean;
  selected: string | null;
  onOpen: (r: Route) => void;
}): ReactNode {
  const { failed, reload } = inbox;
  const data = useSettled(inbox.data, covered);
  const [refreshing, setRefreshing] = useState(false);
  const [recentFilter, setRecentFilter] = useState<"all" | "failed">("all");
  const c = useTheme();
  const now = useNow(data?.permissions.length ? 1000 : 30_000);
  const refresh = () => {
    setRefreshing(true);
    void reload().finally(() => setRefreshing(false));
  };
  const waiting = data ? waitingItems(data, now) : [];
  const running = data ? runningCards(data) : [];
  const activeTopics = data ? runningTopics(data, now) : [];
  const runningTotal = running.length + activeTopics.length;
  const finished = data ? finishedCards(data) : [];
  const failedCount = finished.filter((card) => cardOutcome(card) === "failed").length;
  const activeFilter = failedCount > 0 ? recentFilter : "all";
  const filteredFinished = activeFilter === "failed" ? finished.filter((card) => cardOutcome(card) === "failed") : finished;
  const recentShown = filteredFinished.slice(0, RECENT_FINISHED_LIMIT);
  const hasMoreHistory = finished.length > RECENT_FINISHED_LIMIT;
  const isTotallyEmpty =
    data !== null && waiting.length === 0 && runningTotal === 0 && finished.length === 0 && !failed;
  const pickFilter = (next: "all" | "failed") => {
    if (next === activeFilter) return;
    native.haptic("step");
    setRecentFilter(next);
  };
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
      {data && waiting.length > 0 && (
        <View style={styles.stack}>
          {waiting.map((item) => {
            const key = `${item.kind}:${item.id}`;
            const route: Route = item.kind === "topic" ? { kind: "chat", id: item.id } : { kind: item.kind, id: item.id };
            const routeId = item.kind === "topic" ? `chat:${item.id}` : key;
            return (
              <Animated.View key={key} entering={FadeIn.duration(220)} exiting={FadeOut.duration(160)} layout={LinearTransition.duration(260)}>
                <Line
                  item={item}
                  data={data}
                  now={now}
                  selected={selected === routeId}
                  onOpen={() => onOpen(route)}
                />
              </Animated.View>
            );
          })}
        </View>
      )}
      {isTotallyEmpty && (
        <Animated.View entering={FadeIn.duration(300)} style={local.empty}>
          <Mark size={104} happy />
          <Txt size="heading" tone="inkSoft" medium>
            {t.home.empty}
          </Txt>
        </Animated.View>
      )}
      {data && runningTotal > 0 && (
        <Animated.View layout={LinearTransition.duration(260)} style={local.group}>
          <Label count={runningTotal}>{t.home.running}</Label>
          <Card>
            {activeTopics.map((topic, i) => {
              const isSelected = selected === `chat:${topic.id}`;
              const showWorkspace = Boolean(topic.domain) && topic.domain !== "all";
              return (
                <Press key={`chat:${topic.id}`} flat selected={isSelected} onPress={() => onOpen({ kind: "chat", id: topic.id })}>
                  {(pressed) => (
                    <View style={[styles.line, local.runningCard, (pressed || isSelected) && { backgroundColor: c.held }]}>
                      <Spinner size={20} />
                      <View style={[styles.line, local.runningText, i > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.line }]}>
                        <View style={styles.itemBody}>
                          <Txt lines={2}>
                            {topic.id === MAIN ? t.chat.title : topic.title || t.chat.newTopic}
                          </Txt>
                          <View style={styles.wrap}>
                            <View style={local.filesTag}>
                              <Icon name="chat" size={12} color={c.brandInk} />
                              <Txt size="small" tone="brandInk">
                                {t.home.chatRunning}
                              </Txt>
                            </View>
                            {showWorkspace && <WorkspaceTag data={data} id={topic.domain} />}
                          </View>
                        </View>
                        <Icon name="next" size={16} color={c.strong} />
                      </View>
                    </View>
                  )}
                </Press>
              );
            })}
            {running.map((card, i) => {
              const isSelected = selected === `card:${card.id}`;
              const needsTopLine = i > 0 || activeTopics.length > 0;
              return (
                <Press key={card.id} flat selected={isSelected} onPress={() => onOpen({ kind: "card", id: card.id })}>
                  {(pressed) => (
                    <View style={[styles.line, local.runningCard, (pressed || isSelected) && { backgroundColor: c.held }]}>
                      <Spinner size={20} />
                      <View style={[styles.line, local.runningText, needsTopLine && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.line }]}>
                        <Txt lines={2} style={styles.shrink}>
                          {card.title || t.common.untitled}
                        </Txt>
                        <WorkspaceTag data={data} id={card.domain} />
                      </View>
                    </View>
                  )}
                </Press>
              );
            })}
          </Card>
        </Animated.View>
      )}
      {data && finished.length > 0 && (
        <Animated.View layout={LinearTransition.duration(260)} style={local.group}>
          <Label
            count={filteredFinished.length}
            action={
              failedCount > 0 ? (
                <View style={local.filterRow}>
                  <Chip
                    label={t.home.filterAll}
                    selected={activeFilter === "all"}
                    onPress={() => pickFilter("all")}
                  />
                  <Chip
                    label={t.home.filterFailed}
                    count={failedCount}
                    selected={activeFilter === "failed"}
                    onPress={() => pickFilter("failed")}
                  />
                </View>
              ) : undefined
            }
          >
            {t.home.recent}
          </Label>
          <Card>
            {recentShown.map((card, i) => (
              <FinishedRow
                key={card.id}
                card={card}
                data={data}
                now={now}
                first={i === 0}
                selected={selected === `card:${card.id}`}
                onOpen={() => onOpen({ kind: "card", id: card.id })}
              />
            ))}
            {hasMoreHistory && (
              <Press
                flat
                selected={selected === "taskHistory"}
                onPress={() => onOpen({ kind: "taskHistory" })}
              >
                {(pressed) => (
                  <View
                    style={[
                      styles.line,
                      local.moreRow,
                      { borderTopColor: c.line },
                      (pressed || selected === "taskHistory") && { backgroundColor: c.held },
                    ]}
                  >
                    <Txt size="small" tone="brandInk" medium style={styles.shrink}>
                      {t.home.allHistory(finished.length)}
                    </Txt>
                    <Icon name="next" size={14} color={c.brandInk} />
                  </View>
                )}
              </Press>
            )}
          </Card>
        </Animated.View>
      )}
    </Screen>
  );
}

const local = StyleSheet.create({
  tile: { width: 36, height: 36, borderRadius: 10, borderCurve: "continuous", alignItems: "center", justifyContent: "center" },
  inRing: { alignItems: "center", justifyContent: "center" },
  empty: { alignItems: "center", gap: 20, paddingTop: 120, paddingBottom: 64 },
  group: { marginTop: 4, gap: 6 },
  runningCard: { gap: 12, paddingLeft: 14 },
  runningText: { flex: 1, minHeight: 46, paddingVertical: 8, paddingRight: 14, gap: 10 },
  filterRow: { flexDirection: "row", alignItems: "center", gap: 6, marginLeft: "auto" },
  finishedCard: { flexDirection: "row", paddingLeft: 14 },
  badgeCol: { paddingTop: 13, paddingRight: 11 },
  badge: { width: 22, height: 22, borderRadius: 11, alignItems: "center", justifyContent: "center" },
  finishedBodyWrap: { flex: 1, paddingVertical: 10, paddingRight: 14, gap: 10 },
  filesTag: { flexDirection: "row", alignItems: "center", gap: 3 },
  moreRow: { borderTopWidth: StyleSheet.hairlineWidth, minHeight: 44, paddingHorizontal: 14 },
});
