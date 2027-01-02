import { useState } from "react";
import { StyleSheet, View } from "react-native";
import { childState, t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import type { Topic } from "../../logic/chat.ts";
import { foldChildren, type Child } from "../../logic/children.ts";
import { formatTopicTime, type TopicGroup } from "../../logic/topics.ts";
import { animateLayout } from "../../motion";
import type { Desk, Route } from "../../nav";
import { useTheme } from "../../theme";
import { Dot, ItemCard, Press, Txt, styles } from "../../ui";
import { WorkspaceTag, colorOf } from "../home/WorkspaceTag";
import { StateMark, stateTone } from "./SubagentList";

/** Rows below the card they belong to. */
export const nested = StyleSheet.create({
  list: {
    marginLeft: 18,
    marginTop: 4,
    marginBottom: 4,
    paddingLeft: 6,
    borderLeftWidth: StyleSheet.hairlineWidth,
  },
  row: { minHeight: 40, gap: 8, paddingHorizontal: 8, borderRadius: 10, borderCurve: "continuous" },
});

function ChildRow({ child, selected, onOpen }: { child: Child; selected: boolean; onOpen: () => void }) {
  const c = useTheme();
  return (
    <Press flat selected={selected} onPress={onOpen}>
      {(pressed) => (
        <View style={[styles.line, nested.row, (pressed || selected) && { backgroundColor: c.held }]}>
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
export function Children({
  items,
  selectedChildId,
  onOpen,
}: {
  items: readonly Child[];
  selectedChildId: string | null;
  onOpen: (r: Route) => void;
}) {
  const c = useTheme();
  const [open, setOpen] = useState(false);
  const { shown, done } = foldChildren(items, selectedChildId);
  const row = (child: Child) => (
    <ChildRow
      key={child.id}
      child={child}
      selected={selectedChildId === child.id}
      onOpen={() => onOpen({ kind: "child", id: child.id })}
    />
  );
  return (
    <View style={[nested.list, { borderLeftColor: c.line }]}>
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
          <View style={[styles.line, nested.row]}>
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

export function StatusNote({ topic }: { topic: Topic }) {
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

export function TopicRow({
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
        <Children items={topic.children} selectedChildId={selectedChildId} onOpen={onOpen} />
      )}
    </View>
  );
}

const local = StyleSheet.create({
  mark: { width: 14, alignItems: "center" },
  kind: { borderRadius: 6, borderCurve: "continuous", paddingHorizontal: 6 },
  state: { marginLeft: "auto" },
  turned: { transform: [{ rotate: "180deg" }] },
});
