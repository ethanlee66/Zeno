import { useState, type ReactNode } from "react";
import { ActivityIndicator, StyleSheet, View } from "react-native";
import type { LinkState } from "../../../modules/zeno-link/src/ZenoLink";
import { useNow, useSettled, type Inbox } from "../../hooks";
import { t, toolTitle } from "../../i18n";
import { Spinner, TimeRing } from "../../Icons";
import { MAIN } from "../../logic/chat.ts";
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
import { useTheme } from "../../theme";
import { ItemCard, Label, Link, Note, Press, Screen, Txt, styles } from "../../ui";
import { AskBar, CHAT, ConnectionMark } from "./bars";
import { WorkspaceTag, colorOf } from "./WorkspaceTag";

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

/** What waits for a decision, and what runs. */
export function WaitingTab({
  inbox,
  link,
  tabs,
  covered,
  selected,
  onOpen,
}: {
  inbox: Inbox;
  link: LinkState;
  tabs: ReactNode;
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
  const line = (item: Item, data: Snapshot) => {
    const { head, domain } = lineOf(item);
    const key = `${item.kind}:${item.id}`;
    return (
      <ItemCard
        key={key}
        selected={selected === key}
        color={colorOf(data, domain)}
        onPress={() => onOpen({ kind: item.kind, id: item.id })}
      >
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
        {item.kind === "permission" && <TimeRing seconds={secondsLeft(item.permission.deadline, now)} />}
      </ItemCard>
    );
  };
  const empty = data !== null && waiting.length === 0 && !failed;
  return (
    <Screen
      below={tabs}
      right={<ConnectionMark link={link} onPress={() => onOpen({ kind: "status" })} />}
      onRefresh={refresh}
      refreshing={refreshing}
      footer={selected !== CHAT && <AskBar onPress={() => onOpen({ kind: "chat", id: MAIN })} />}
    >
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void reload()} />}>
          {data ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {!data && !failed && <ActivityIndicator color={c.brand} style={styles.loading} />}
      {data && waiting.length > 0 && (
        <View style={styles.stack}>{waiting.map((item) => line(item, data))}</View>
      )}
      {empty && (
        <View style={local.empty}>
          <Mark size={84} happy />
          <Txt size="heading" bold>
            {t.home.empty}
          </Txt>
        </View>
      )}
      {data && running.length > 0 && (
        <View style={local.running}>
          <Label dot={c.ai} count={running.length}>
            {t.home.running}
          </Label>
          {running.map((card) => {
            const isSelected = selected === `card:${card.id}`;
            return (
              <Press
                key={card.id}
                selected={isSelected}
                onPress={() => onOpen({ kind: "card", id: card.id })}
              >
                {(pressed) => {
                  const idle = pressed ? c.pill : "transparent";
                  return (
                    <View
                      style={[
                        styles.line,
                        local.runningCard,
                        { backgroundColor: isSelected ? c.card : idle },
                      ]}
                    >
                      <Spinner />
                      <Txt lines={1} style={styles.shrink}>
                        {card.title || t.common.untitled}
                      </Txt>
                      <WorkspaceTag data={data} id={card.domain} />
                    </View>
                  );
                }}
              </Press>
            );
          })}
        </View>
      )}
    </Screen>
  );
}

const local = StyleSheet.create({
  empty: { alignItems: "center", gap: 20, paddingTop: 72, paddingBottom: 56 },
  running: { marginTop: 6 },
  runningCard: { gap: 12, minHeight: 48, paddingHorizontal: 4, borderRadius: 12 },
});
