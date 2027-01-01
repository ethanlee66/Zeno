import { useMemo, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { Bones } from "../../Bones";
import { useMounted, useNow } from "../../hooks";
import { childState, t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { MAIN, newSessionId, type Topic } from "../../logic/chat.ts";
import { foldChildren, type Child } from "../../logic/children.ts";
import { formatTopicTime, groupTopics, splitTopics, type TopicGroup } from "../../logic/topics.ts";
import { Mark } from "../../Mark";
import { animateLayout, Resting } from "../../motion";
import { routeKey, type Desk, type Route } from "../../nav";
import { Screen } from "../../Screen";
import { useTheme } from "../../theme";
import { useTopics } from "../../topics";
import { Dot, ItemCard, Label, Link, Note, Press, Txt, styles } from "../../ui";
import { DOCK } from "../home/Dock";
import { WorkspaceTag, colorOf } from "../home/WorkspaceTag";
import { StateMark, stateTone } from "./SubagentList";

const REFRESH_MS = 5000;

function ChildRow({ child, selected, onOpen }: { child: Child; selected: boolean; onOpen: () => void }) {
  const c = useTheme();
  return (
    <Press flat selected={selected} onPress={onOpen}>
      {(pressed) => (
        <View style={[styles.line, local.child, (pressed || selected) && { backgroundColor: c.held }]}>
          <View style={local.mark}>
            <StateMark state={child.state} />
          </View>
          <Txt lines={1} medium={child.unseen || selected} style={styles.shrink}>
            {child.title || t.chat.newTopic}
          </Txt>
          {child.isTodo && (
            <View style={[local.kind, { backgroundColor: c.pill }]}>
              <Txt size="small" tone="inkSoft">
                {t.todos.title}
              </Txt>
            </View>
          )}
          <Txt size="small" tone={stateTone(child.state)} lines={1} style={local.state}>
            {childState(child.state, child.unseen)}
          </Txt>
        </View>
      )}
    </Press>
  );
}

/** What Zeno opened from a topic, nested below it. */
function Children({
  topic,
  selectedChildId,
  onOpen,
}: {
  topic: Topic;
  selectedChildId: string | null;
  onOpen: (r: Route) => void;
}) {
  const c = useTheme();
  const [open, setOpen] = useState(false);
  const { shown, done } = foldChildren(topic.children, selectedChildId);
  const row = (child: Child) => (
    <ChildRow
      key={child.id}
      child={child}
      selected={selectedChildId === child.id}
      onOpen={() => onOpen({ kind: "child", id: child.id })}
    />
  );
  return (
    <View style={[local.children, { borderLeftColor: c.line }]}>
      {shown.map(row)}
      {done.length > 0 && (
        <Press
          flat
          expanded={open}
          onPress={() => {
            animateLayout(200);
            setOpen(!open);
          }}
        >
          <View style={[styles.line, local.child]}>
            <Txt size="small" tone="inkMuted">
              {t.chat.childrenDone(done.length)}
            </Txt>
            <View style={open && local.turned}>
              <Icon name="down" size={15} color={c.inkMuted} />
            </View>
          </View>
        </Press>
      )}
      {open && done.map(row)}
    </View>
  );
}

function StatusNote({ topic }: { topic: Topic }) {
  const c = useTheme();
  if (topic.pendingPermission) {
    return (
      <View style={styles.line}>
        <Dot color={c.amberDot} />
        <Txt size="small" medium tone="amber">
          {t.chat.needsOwner}
        </Txt>
      </View>
    );
  }
  if (topic.pendingQuestion) {
    return (
      <View style={styles.line}>
        <Dot color={c.brand} />
        <Txt size="small" medium tone="brandInk">
          {t.home.choiceWaiting}
        </Txt>
      </View>
    );
  }
  if (topic.queueCount > 0) {
    return (
      <Txt size="small" tone="inkMuted" style={styles.digits}>
        {t.chat.queued(topic.queueCount)}
      </Txt>
    );
  }
  return null;
}

function TopicRow({
  topic,
  group,
  desk,
  now,
  selected,
  selectedChildId,
  onOpen,
}: {
  topic: Topic;
  group: TopicGroup;
  desk: Desk;
  now: number;
  selected: boolean;
  selectedChildId: string | null;
  onOpen: (r: Route) => void;
}) {
  const c = useTheme();
  const { inbox } = desk;
  const showWorkspace = Boolean(inbox.data && topic.domain !== "all");
  const accent = showWorkspace && inbox.data ? colorOf(inbox.data, topic.domain) : c.brand;
  const timeText = formatTopicTime(topic.activeAt, now, group);
  const hasStatus = topic.pendingPermission || topic.pendingQuestion || topic.queueCount > 0;
  return (
    <View>
      <ItemCard
        selected={selected}
        color={accent}
        onPress={() => onOpen({ kind: "chat", id: topic.id, domain: topic.domain })}
      >
        <View style={styles.itemBody}>
          <Txt medium lines={2}>
            {topic.title || t.chat.newTopic}
          </Txt>
          {(showWorkspace || hasStatus) && (
            <View style={styles.wrap}>
              {showWorkspace && inbox.data && <WorkspaceTag data={inbox.data} id={topic.domain} />}
              <StatusNote topic={topic} />
            </View>
          )}
        </View>
        {topic.running && !topic.needsOwner ? (
          <Spinner size={16} />
        ) : (
          Boolean(timeText) && (
            <Txt size="small" tone="inkMuted" style={styles.digits}>
              {timeText}
            </Txt>
          )
        )}
      </ItemCard>
      {topic.children.length > 0 && (
        <Children topic={topic} selectedChildId={selectedChildId} onOpen={onOpen} />
      )}
    </View>
  );
}

/** The Ask Zeno session list tab, aligned with the desktop SessionRail. */
export function AskTab({
  desk,
  computer,
  active,
  selected,
  onOpen,
}: {
  desk: Desk;
  computer: ReactNode;
  active: boolean;
  selected: string | null;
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
  const { main, parallels } = useMemo(() => splitTopics(topics), [topics]);
  const groups = useMemo(() => groupTopics(parallels, now), [parallels, now]);
  const selectedChatId = selected?.startsWith("chat:") ? selected.slice(5) : null;
  const selectedChildId = selected?.startsWith("child:") ? selected.slice(6) : null;
  const isNewDraft = Boolean(
    selectedChatId && selectedChatId !== MAIN && !parallels.some((x) => x.id === selectedChatId),
  );
  const mainSelected = selected === routeKey({ kind: "chat", id: MAIN });
  const mainHasStatus = main.pendingPermission || main.pendingQuestion || main.queueCount > 0;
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
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void reload()} />}>
          {topics ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {desk.canSend && (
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
      <View>
        <ItemCard
          selected={mainSelected}
          color={c.brand}
          onPress={() => onOpen({ kind: "chat", id: MAIN })}
        >
          <Resting value>
            <Mark size={26} />
          </Resting>
          <View style={styles.itemBody}>
            <Txt medium lines={1}>
              {t.chat.main}
            </Txt>
            {mainHasStatus && (
              <View style={styles.wrap}>
                <StatusNote topic={main} />
              </View>
            )}
          </View>
          {main.running && !main.needsOwner ? <Spinner size={16} /> : null}
        </ItemCard>
        {main.children.length > 0 && (
          <Children topic={main} selectedChildId={selectedChildId} onOpen={onOpen} />
        )}
      </View>
      {isNewDraft && selectedChatId && (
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
      {groups.map(({ group, items }) => (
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
      {topics !== null && !isNewDraft && parallels.length === 0 && (
        <Txt size="small" tone="inkMuted" style={[styles.centerText, local.emptyParallel]}>
          {t.chat.emptyParallel}
        </Txt>
      )}
    </Screen>
  );
}

const local = StyleSheet.create({
  newTopic: {
    minHeight: 42,
    borderRadius: 14,
    borderCurve: "continuous",
    borderWidth: 1,
    justifyContent: "center",
    paddingHorizontal: 14,
  },
  group: { marginTop: 4, gap: 6 },
  children: {
    marginLeft: 18,
    marginTop: 4,
    marginBottom: 4,
    paddingLeft: 6,
    borderLeftWidth: StyleSheet.hairlineWidth,
  },
  child: { minHeight: 40, gap: 8, paddingHorizontal: 8, borderRadius: 10, borderCurve: "continuous" },
  mark: { width: 14, alignItems: "center" },
  kind: { borderRadius: 6, borderCurve: "continuous", paddingHorizontal: 6 },
  state: { marginLeft: "auto" },
  turned: { transform: [{ rotate: "180deg" }] },
  emptyParallel: { marginTop: 18, paddingHorizontal: 16 },
});
