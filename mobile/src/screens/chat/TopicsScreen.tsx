import { useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { useMounted, useNow } from "../../hooks";
import { childState, t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { MAIN, newSessionId, type Topic } from "../../logic/chat.ts";
import { foldChildren, type Child } from "../../logic/children.ts";
import { animateLayout } from "../../motion";
import type { Desk } from "../../nav";
import { Bones } from "../../Bones";
import { Screen } from "../../Screen";
import { useTheme } from "../../theme";
import { useTopics } from "../../topics";
import { Button, Dot, ItemCard, Link, Note, Press, Txt, styles } from "../../ui";
import { WorkspaceTag } from "../Home";
import { StateMark, stateTone } from "./SubagentList";

const REFRESH_MS = 5000;

function ChildRow({ child, onOpen }: { child: Child; onOpen: () => void }) {
  const c = useTheme();
  return (
    <Press onPress={onOpen}>
      {(pressed) => (
        <View style={[styles.line, local.child, pressed && { backgroundColor: c.held }]}>
          <View style={local.mark}>
            <StateMark state={child.state} />
          </View>
          <Txt lines={1} medium={child.unseen} style={styles.shrink}>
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

/** What Zeno opened from a topic, below it. */
function Children({ topic, desk }: { topic: Topic; desk: Desk }) {
  const c = useTheme();
  const [open, setOpen] = useState(false);
  const { shown, done } = foldChildren(topic.children);
  const row = (child: Child) => (
    <ChildRow key={child.id} child={child} onOpen={() => desk.nav.push({ kind: "child", id: child.id })} />
  );
  return (
    <View style={[local.children, { borderLeftColor: c.line }]}>
      {shown.map(row)}
      {done.length > 0 && (
        <Press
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

export function TopicsScreen({ desk, active }: { desk: Desk; active: boolean }): ReactNode {
  const c = useTheme();
  const { inbox, nav } = desk;
  const { topics, failed, reload } = useTopics(active, REFRESH_MS);
  const [refreshing, setRefreshing] = useState(false);
  const mounted = useMounted();
  const now = useNow(30_000);
  const refresh = () => {
    setRefreshing(true);
    void reload().finally(() => mounted.current && setRefreshing(false));
  };
  const create = () => nav.push({ kind: "chat", id: newSessionId() });
  // The main chat has its own button; here it only stands above its child topics.
  const listed = topics?.filter((x) => x.id !== MAIN || x.children.length > 0);
  return (
    <Screen
      title={t.chat.topics}
      onBack={nav.back}
      onRefresh={refresh}
      refreshing={refreshing}
      footer={desk.canSend && <Button kind="primary" label={t.chat.newTopic} onPress={create} />}
    >
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void reload()} />}>
          {topics ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {!topics && !failed && <Bones rows={4} />}
      {listed?.length === 0 && (
        <Txt tone="inkMuted" style={[styles.centerText, styles.loading]}>
          {t.chat.noTopics}
        </Txt>
      )}
      <View style={styles.stack}>
        {listed?.map((topic) => (
          <View key={topic.id}>
            <ItemCard onPress={() => nav.push({ kind: "chat", id: topic.id, domain: topic.domain })}>
              <View style={styles.itemBody}>
                <Txt medium lines={2}>
                  {topic.id === MAIN ? t.chat.title : topic.title || t.chat.newTopic}
                </Txt>
                <View style={styles.wrap}>
                  {inbox.data && topic.domain !== "all" && <WorkspaceTag data={inbox.data} id={topic.domain} />}
                  <Txt size="small" tone="inkMuted" style={styles.digits}>
                    {topic.running ? t.chat.running : t.age(now - topic.updatedAt)}
                  </Txt>
                  {topic.needsOwner && (
                    <View style={styles.line}>
                      <Dot color={c.brand} />
                      <Txt size="small" tone="brandInk">
                        {topic.pendingQuestion && !topic.pendingPermission ? t.home.choiceWaiting : t.chat.needsOwner}
                      </Txt>
                    </View>
                  )}
                </View>
              </View>
              {topic.running && !topic.needsOwner && <Spinner />}
            </ItemCard>
            {topic.children.length > 0 && <Children topic={topic} desk={desk} />}
          </View>
        ))}
      </View>
    </Screen>
  );
}

const local = StyleSheet.create({
  children: { marginLeft: 18, marginTop: 4, marginBottom: 4, paddingLeft: 6, borderLeftWidth: StyleSheet.hairlineWidth },
  child: { minHeight: 40, gap: 8, paddingHorizontal: 8, borderRadius: 10, borderCurve: "continuous" },
  mark: { width: 14, alignItems: "center" },
  kind: { borderRadius: 6, borderCurve: "continuous", paddingHorizontal: 6 },
  state: { marginLeft: "auto" },
  turned: { transform: [{ rotate: "180deg" }] },
});
