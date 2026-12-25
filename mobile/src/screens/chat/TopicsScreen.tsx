import { useCallback, useEffect, useState, type ReactNode } from "react";
import { View } from "react-native";
import { loadTopics } from "../../api";
import { useForeground, useMounted, useNow } from "../../hooks";
import { t } from "../../i18n";
import { Spinner } from "../../Icons";
import { MAIN, newSessionId, type Topic } from "../../logic/chat.ts";
import type { Desk } from "../../nav";
import { Bones } from "../../Bones";
import { Screen } from "../../Screen";
import { useTheme } from "../../theme";
import { Button, Dot, ItemCard, Link, Note, Txt, styles } from "../../ui";
import { WorkspaceTag } from "../Home";

const REFRESH_MS = 5000;
/** Shown until the computer has answered again. In memory only. */
let seen: Topic[] | null = null;
export const forgetTopics = (): void => {
  seen = null;
};

export function TopicsScreen({ desk, active }: { desk: Desk; active: boolean }): ReactNode {
  const c = useTheme();
  const { inbox, nav } = desk;
  const [topics, setTopics] = useState<Topic[] | null>(seen);
  const [failed, setFailed] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const mounted = useMounted();
  const now = useNow(30_000);
  const load = useCallback(async () => {
    const next = await loadTopics();
    if (!mounted.current) return;
    setFailed(!next);
    if (next) setTopics((seen = next.filter((x) => x.id !== MAIN)));
  }, [mounted]);
  useForeground(load);
  // Also when a topic on top of it was closed.
  useEffect(() => {
    if (!active) return;
    void load();
    const timer = setInterval(() => void load(), REFRESH_MS);
    return () => clearInterval(timer);
  }, [active, load]);
  const refresh = () => {
    setRefreshing(true);
    void load().finally(() => mounted.current && setRefreshing(false));
  };
  const create = () => nav.push({ kind: "chat", id: newSessionId() });
  return (
    <Screen
      title={t.chat.topics}
      onBack={nav.back}
      onRefresh={refresh}
      refreshing={refreshing}
      footer={desk.canSend && <Button kind="primary" label={t.chat.newTopic} onPress={create} />}
    >
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void load()} />}>
          {topics ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {!topics && !failed && <Bones rows={4} />}
      {topics?.length === 0 && (
        <Txt tone="inkMuted" style={[styles.centerText, styles.loading]}>
          {t.chat.noTopics}
        </Txt>
      )}
      <View style={styles.stack}>
        {topics?.map((topic) => (
          <ItemCard key={topic.id} onPress={() => nav.push({ kind: "chat", id: topic.id, domain: topic.domain })}>
            <View style={styles.itemBody}>
              <Txt medium lines={2}>
                {topic.title || t.chat.newTopic}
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
                      {t.chat.needsOwner}
                    </Txt>
                  </View>
                )}
              </View>
            </View>
            {topic.running && !topic.needsOwner && <Spinner />}
          </ItemCard>
        ))}
      </View>
    </Screen>
  );
}
