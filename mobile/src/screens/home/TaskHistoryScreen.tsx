import { useMemo, useState, type ReactNode } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import Animated from "react-native-reanimated";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { Bones } from "../../Bones";
import { useNow } from "../../hooks";
import { t } from "../../i18n";
import { cardOutcome, finishedCards, type CardOutcome } from "../../logic/model.ts";
import type { Desk } from "../../nav";
import { Screen } from "../../Screen";
import { useTheme } from "../../theme";
import { Dot, Link, Note, RADIUS, Txt, styles } from "../../ui";
import { Chip } from "../todos/WhenPicker";
import { FinishedRow } from "./WaitingTab";

type StatusFilter = "all" | CardOutcome;

/** Full list of finished, failed and stopped dispatched tasks with status, workspace and standalone filters. */
export function TaskHistoryScreen({ desk }: { desk: Desk }): ReactNode {
  const c = useTheme();
  const { inbox, nav } = desk;
  const { data, failed, reload } = inbox;
  const now = useNow(30_000);
  const [refreshing, setRefreshing] = useState(false);
  const [status, setStatus] = useState<StatusFilter>("all");
  const [domain, setDomain] = useState<string | null>(null);
  const [standaloneOnly, setStandaloneOnly] = useState(false);

  const refresh = () => {
    setRefreshing(true);
    void reload().finally(() => setRefreshing(false));
  };

  const allFinished = useMemo(() => (data ? finishedCards(data) : []), [data]);
  const counts = useMemo(() => {
    const out = { all: allFinished.length, completed: 0, failed: 0, cancelled: 0, standalone: 0 };
    for (const card of allFinished) {
      out[cardOutcome(card)]++;
      if (!card.todoId) out.standalone++;
    }
    return out;
  }, [allFinished]);

  const activeDomain =
    domain && data?.workspaces.some((w) => w.id === domain) ? domain : null;

  const shown = useMemo(
    () =>
      allFinished.filter((card) => {
        if (status !== "all" && cardOutcome(card) !== status) return false;
        if (activeDomain && card.domain !== activeDomain) return false;
        if (standaloneOnly && card.todoId !== null) return false;
        return true;
      }),
    [allFinished, status, activeDomain, standaloneOnly],
  );

  const pickStatus = (next: StatusFilter) => {
    if (next === status) return;
    native.haptic("step");
    setStatus(next);
  };
  const pickDomain = (next: string | null) => {
    if (next === activeDomain) return;
    native.haptic("step");
    setDomain(next);
  };
  const toggleStandalone = () => {
    native.haptic("step");
    setStandaloneOnly((v) => !v);
  };

  const workspaces = data?.workspaces ?? [];
  const hasMixedSources = counts.standalone > 0 && counts.standalone < counts.all;

  const header = (
    <View style={local.header}>
      {failed && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={() => void reload()} />}>
          {data ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {data && allFinished.length > 0 && (
        <View style={local.filters}>
          <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={local.chips}>
            <Chip
              label={t.home.filterAll}
              count={counts.all}
              selected={status === "all"}
              onPress={() => pickStatus("all")}
            />
            {counts.completed > 0 && (
              <Chip
                label={t.home.filterCompleted}
                count={counts.completed}
                selected={status === "completed"}
                onPress={() => pickStatus("completed")}
              />
            )}
            {counts.failed > 0 && (
              <Chip
                label={t.home.filterFailed}
                count={counts.failed}
                selected={status === "failed"}
                onPress={() => pickStatus("failed")}
              />
            )}
            {counts.cancelled > 0 && (
              <Chip
                label={t.home.filterCancelled}
                count={counts.cancelled}
                selected={status === "cancelled"}
                onPress={() => pickStatus("cancelled")}
              />
            )}
            {hasMixedSources && (
              <Chip
                label={t.home.standaloneOnly}
                count={counts.standalone}
                selected={standaloneOnly}
                onPress={toggleStandalone}
              />
            )}
          </ScrollView>
          {workspaces.length >= 2 && (
            <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={local.chips}>
              <Chip
                label={t.todos.all}
                selected={activeDomain === null}
                onPress={() => pickDomain(null)}
              />
              {workspaces.map((w) => (
                <Chip
                  key={w.id}
                  label={w.label}
                  selected={w.id === activeDomain}
                  onPress={() => pickDomain(w.id === activeDomain ? null : w.id)}
                  left={<Dot color={w.color ?? c.inkMuted} />}
                />
              ))}
            </ScrollView>
          )}
        </View>
      )}
      {!data && !failed && <Bones rows={6} />}
      {data && shown.length === 0 && (
        <Txt tone="inkMuted" style={[styles.centerText, styles.loading]}>
          {allFinished.length === 0 ? t.home.noHistory : t.home.noMatchingHistory}
        </Txt>
      )}
    </View>
  );

  return (
    <Screen
      title={t.home.historyTitle}
      onBack={nav.back}
      onRefresh={refresh}
      refreshing={refreshing}
      body={(bits) => (
        <Animated.FlatList
          {...bits}
          ref={bits.ref as never}
          style={styles.fill}
          data={shown}
          keyExtractor={(card) => card.id}
          contentContainerStyle={[bits.contentContainerStyle, local.list]}
          initialNumToRender={14}
          maxToRenderPerBatch={8}
          windowSize={5}
          ListHeaderComponent={header}
          renderItem={({ item: card, index }) => {
            const first = index === 0;
            const last = index === shown.length - 1;
            return (
              <View
                style={[
                  { backgroundColor: c.card },
                  (first || last) && local.clip,
                  first && local.first,
                  last && local.last,
                ]}
              >
                {data && (
                  <FinishedRow
                    card={card}
                    data={data}
                    now={now}
                    first={first}
                    hideWorkspace={activeDomain !== null}
                    onOpen={() => nav.push({ kind: "card", id: card.id })}
                  />
                )}
              </View>
            );
          }}
        />
      )}
    />
  );
}

const local = StyleSheet.create({
  header: { gap: 10, paddingBottom: 10 },
  filters: { gap: 8, marginHorizontal: -16 },
  chips: { gap: 6, paddingHorizontal: 16 },
  list: { gap: 0 },
  clip: { overflow: "hidden", borderCurve: "continuous" },
  first: { borderTopLeftRadius: RADIUS, borderTopRightRadius: RADIUS },
  last: { borderBottomLeftRadius: RADIUS, borderBottomRightRadius: RADIUS },
});
