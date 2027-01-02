import { useMemo, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { Bones } from "../../Bones";
import { useMounted, useNow } from "../../hooks";
import { t } from "../../i18n";
import { Icon } from "../../Icons";
import { newSessionId } from "../../logic/chat.ts";
import { crewRows, partOf, topicsNews, type AskPart } from "../../logic/crews.ts";
import { groupTopics, type AskRoute } from "../../logic/topics.ts";
import { routeKey, type Desk, type Route } from "../../nav";
import { Screen } from "../../Screen";
import { useTheme } from "../../theme";
import { useTopics } from "../../topics";
import { ItemCard, Label, Link, Note, Press, Txt, styles } from "../../ui";
import { DOCK } from "../home/Dock";
import { Chip } from "../todos/WhenPicker";
import { CrewCard, newsColor, newsName } from "./CrewCard";
import { TopicRow } from "./TopicRows";

const REFRESH_MS = 5000;

/** The list that is shown: the one with what was opened last, until the owner picks the other. */
function usePart(natural: AskPart, openedKey: string | null): [AskPart, (part: AskPart) => void] {
  const [picked, setPicked] = useState<{ part: AskPart; at: string | null } | null>(null);
  // Something else was opened since.
  if (picked && picked.at !== openedKey) setPicked(null);
  const part = picked?.at === openedKey ? picked.part : natural;
  return [part, (next) => setPicked({ part: next, at: openedKey })];
}

/** The Ask Zeno session list tab, aligned with the desktop SessionRail. */
export function AskTab({
  desk,
  computer,
  active,
  selected,
  opened,
  draft,
  onOpen,
}: {
  desk: Desk;
  computer: ReactNode;
  active: boolean;
  selected: string | null;
  /** The chat or child topic that is open, else the one opened last. */
  opened: AskRoute | null;
  /** The new chat that opened by itself beside the list. */
  draft: string;
  onOpen: (r: Route) => void;
}): ReactNode {
  const c = useTheme();
  const { topics, failed, reload } = useTopics(active, REFRESH_MS);
  const [refreshing, setRefreshing] = useState(false);
  const mounted = useMounted();
  const now = useNow(30_000);
  const refresh = () => {
    setRefreshing(true);
    void reload().finally(() => mounted.current && setRefreshing(false));
  };
  const create = () => {
    native.haptic("tick");
    onOpen({ kind: "chat", id: newSessionId() });
  };
  const [part, setPart] = usePart(partOf(topics, opened), opened && routeKey(opened));
  const chats = useMemo(() => topics?.filter((x) => !x.crew) ?? [], [topics]);
  const crews = useMemo(() => crewRows(topics ?? []), [topics]);
  const groups = useMemo(() => groupTopics(chats, now), [chats, now]);
  const news = useMemo(
    () => ({ chats: topicsNews(chats), bots: topicsNews(crews.map((x) => x.lead)) }),
    [chats, crews],
  );
  const selectedChatId = selected?.startsWith("chat:") ? selected.slice(5) : null;
  const selectedChildId = selected?.startsWith("child:") ? selected.slice(6) : null;
  // The one that opened by itself was not asked for, so it has no row.
  const isNewDraft =
    selectedChatId !== null && selectedChatId !== draft && !topics?.some((x) => x.id === selectedChatId);
  const tab = (id: AskPart, label: string) => {
    const hidden = part === id ? null : news[id];
    return (
      <Chip
        label={label}
        selected={part === id}
        dot={hidden && { color: newsColor(hidden, c), label: newsName(hidden) }}
        onPress={() => {
          if (part === id) return;
          native.haptic("step");
          setPart(id);
        }}
      />
    );
  };
  const empty = part === "bots" ? crews.length === 0 && t.chat.noCrews : chats.length === 0 && !isNewDraft && t.chat.noChats;
  return (
    <Screen
      left={
        <Txt size="heading" bold lines={1}>
          {t.chat.title}
        </Txt>
      }
      right={computer}
      onRefresh={refresh}
      refreshing={refreshing}
      bottom={DOCK}
    >
      <View style={local.parts}>
        {tab("chats", t.chat.topics)}
        {tab("bots", t.chat.bots)}
      </View>
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void reload()} />}>
          {topics ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {part === "chats" && desk.canSend && (
        <Press onPress={create} label={t.chat.newTopic}>
          {(pressed) => (
            <View
              style={[
                styles.line,
                local.newTopic,
                {
                  backgroundColor: pressed ? c.brandBorder : c.brandTint,
                  borderColor: c.brandBorder,
                },
              ]}
            >
              <Icon name="plus" size={17} color={c.brandInk} />
              <Txt medium tone="brandInk">
                {t.chat.newTopic}
              </Txt>
            </View>
          )}
        </Press>
      )}
      {part === "chats" && isNewDraft && (
        <ItemCard
          selected
          color={c.brand}
          onPress={() => onOpen({ kind: "chat", id: selectedChatId })}
        >
          <Icon name="plus" size={17} color={c.brandInk} />
          <View style={styles.itemBody}>
            <Txt medium lines={1}>
              {t.chat.newTopic}
            </Txt>
          </View>
        </ItemCard>
      )}
      {!topics && !failed && <Bones rows={4} />}
      {part === "bots" &&
        crews.map((row) => (
          <CrewCard key={row.id} row={row} selected={selected} selectedChildId={selectedChildId} onOpen={onOpen} />
        ))}
      {part === "chats" &&
        groups.map(({ group, items }) => (
          <View key={group} style={local.group}>
            <Label>{group === "pinned" ? t.chat.pinned : t.chat.days[group]}</Label>
            <View style={styles.stack}>
              {items.map((topic) => (
                <TopicRow
                  key={topic.id}
                  topic={topic}
                  group={group}
                  desk={desk}
                  now={now}
                  selected={selected === routeKey({ kind: "chat", id: topic.id })}
                  selectedChildId={selectedChildId}
                  onOpen={onOpen}
                />
              ))}
            </View>
          </View>
        ))}
      {topics !== null && empty && (
        <Txt size="small" tone="inkMuted" style={[styles.centerText, local.empty]}>
          {empty}
        </Txt>
      )}
    </Screen>
  );
}

const local = StyleSheet.create({
  parts: { flexDirection: "row", gap: 6 },
  newTopic: {
    minHeight: 42,
    borderRadius: 14,
    borderCurve: "continuous",
    borderWidth: 1,
    justifyContent: "center",
    paddingHorizontal: 14,
  },
  group: { marginTop: 4, gap: 6 },
  empty: { marginTop: 18, paddingHorizontal: 16 },
});
