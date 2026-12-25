import { useState, type ComponentProps, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import Animated, { FadeIn, FadeOut, LinearTransition } from "react-native-reanimated";
import { useNow, useSettled, type Inbox } from "../../hooks";
import { t, toolTitle } from "../../i18n";
import { Icon, Spinner, TimeRing } from "../../Icons";
import {
  groupCards,
  isPending,
  runningCards,
  waitingItems,
  type Item,
  type Snapshot,
} from "../../logic/model.ts";
import { clock, secondsLeft } from "../../logic/time.ts";
import { Mark } from "../../Mark";
import type { Route } from "../../nav";
import { Screen } from "../../Screen";
import { Bones } from "../../Bones";
import { useTheme } from "../../theme";
import { Card, ItemCard, Label, Link, Note, Press, Txt, styles } from "../../ui";
import { DOCK } from "./Dock";
import { WorkspaceTag, colorOf } from "./WorkspaceTag";

const ICONS: Record<Item["kind"], ComponentProps<typeof Icon>["name"]> = {
  permission: "key",
  group: "stack",
  card: "spark",
};

/** What a line in the list needs, whatever kind of item it stands for. */
function lineOf(item: Item): { head: string; domain: string } {
  switch (item.kind) {
    case "permission":
      return { head: toolTitle(item.permission.tool), domain: item.permission.domain };
    case "group":
      return { head: item.group.title || t.common.untitled, domain: item.group.domain };
    case "card":
      return { head: item.card.title || t.common.untitled, domain: item.card.domain };
  }
}

/** The time left to answer a permission request, the age of anything else. */
function timeText(item: Item, now: number): string {
  switch (item.kind) {
    case "permission":
      return t.home.left(clock(secondsLeft(item.permission.deadline, now)));
    case "group":
      return t.age(now - item.group.createdAt);
    case "card":
      return t.age(now - item.card.createdAt);
  }
}

/** The kind of a thing, in the colour of its workspace. */
function Tile({ kind, color }: { kind: Item["kind"]; color: string }) {
  return (
    <View style={[local.tile, { backgroundColor: `${color}1c` }]}>
      <Icon name={ICONS[kind]} size={19} color={color} />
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
  const color = colorOf(data, domain);
  return (
    <ItemCard selected={selected} color={color} onPress={onOpen}>
      {item.kind === "permission" ? (
        <View style={local.tile}>
          <TimeRing seconds={secondsLeft(item.permission.deadline, now)} size={36} />
          <View style={[StyleSheet.absoluteFill, local.inRing]}>
            <Icon name={ICONS.permission} size={16} color={c.brandInk} />
          </View>
        </View>
      ) : (
        <Tile kind={item.kind} color={color ?? c.brandInk} />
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
          <WorkspaceTag data={data} id={domain} />
          {item.kind === "group" && (
            <Txt size="small" tone="inkMuted">
              {t.group.count(groupCards(item.group).filter(isPending).length)}
            </Txt>
          )}
          <Txt size="small" tone="inkMuted" style={styles.digits}>
            {timeText(item, now)}
          </Txt>
        </View>
      </View>
      <Icon name="next" size={16} color={c.strong} />
    </ItemCard>
  );
}

/** What waits for a decision, and what runs. */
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
  const c = useTheme();
  const now = useNow(data?.permissions.length ? 1000 : 30_000);
  const refresh = () => {
    setRefreshing(true);
    void reload().finally(() => setRefreshing(false));
  };
  const waiting = data ? waitingItems(data, now) : [];
  const running = data ? runningCards(data) : [];
  const isEmpty = data !== null && waiting.length === 0 && !failed;
  return (
    <Screen left={null} right={computer} onRefresh={refresh} refreshing={refreshing} bottom={DOCK}>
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
            return (
              <Animated.View key={key} entering={FadeIn.duration(220)} exiting={FadeOut.duration(160)} layout={LinearTransition.duration(260)}>
                <Line
                  item={item}
                  data={data}
                  now={now}
                  selected={selected === key}
                  onOpen={() => onOpen({ kind: item.kind, id: item.id })}
                />
              </Animated.View>
            );
          })}
        </View>
      )}
      {isEmpty && (
        <Animated.View entering={FadeIn.duration(300)} style={local.empty}>
          <Mark size={104} happy />
          <Txt size="heading" tone="inkSoft" medium>
            {t.home.empty}
          </Txt>
        </Animated.View>
      )}
      {data && running.length > 0 && (
        <Animated.View layout={LinearTransition.duration(260)} style={local.running}>
          <Label count={running.length}>{t.home.running}</Label>
          <Card>
            {running.map((card, i) => {
              const isSelected = selected === `card:${card.id}`;
              return (
                <Press key={card.id} selected={isSelected} onPress={() => onOpen({ kind: "card", id: card.id })}>
                  {(pressed) => (
                    <View style={[styles.line, local.runningCard, (pressed || isSelected) && { backgroundColor: c.held }]}>
                      <Spinner size={20} />
                      <View style={[styles.line, local.runningText, i > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.line }]}>
                        <Txt lines={1} style={styles.shrink}>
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
    </Screen>
  );
}

const local = StyleSheet.create({
  tile: { width: 36, height: 36, borderRadius: 10, borderCurve: "continuous", alignItems: "center", justifyContent: "center" },
  inRing: { alignItems: "center", justifyContent: "center" },
  empty: { alignItems: "center", gap: 20, paddingTop: 120, paddingBottom: 64 },
  running: { marginTop: 6, gap: 6 },
  runningCard: { gap: 12, paddingLeft: 14 },
  runningText: { flex: 1, minHeight: 46, paddingRight: 14, gap: 12 },
});
