import { useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { loadChatSpawns, retryDispatch, stopDispatch } from "../../api";
import { useMounted, useNow, useReachable } from "../../hooks";
import { childState, formatTraceDuration, t } from "../../i18n";
import { Icon, Spinner } from "../../Icons";
import { canRetry, isUnderway, type Child } from "../../logic/children.ts";
import type { Snapshot } from "../../logic/model.ts";
import { followTopics, nextAsk, routeOf, spawnRows, statesOf, type Helper, type SpawnStatus } from "../../logic/spawns.ts";
import { Resting } from "../../motion";
import type { Route } from "../../nav";
import { useTheme } from "../../theme";
import { Card, Dot, Link, Press, Txt, styles } from "../../ui";
import { WorkspaceTag } from "../home/WorkspaceTag";

export function stateTone(state: string): "live" | "danger" | "amber" | "inkMuted" {
  if (state === "completed") return "live";
  if (state === "failed" || state === "not_started") return "danger";
  return state === "needs_owner" || isUnderway(state) ? "amber" : "inkMuted";
}

export function StateMark({ state }: { state: string }): ReactNode {
  const c = useTheme();
  if (state === "running" || state === "sending") return <Spinner size={14} />;
  if (state === "completed") return <Icon name="check" size={14} color={c.live} />;
  if (state === "failed" || state === "not_started") return <Icon name="close" size={14} color={c.danger} />;
  if (state === "needs_owner") return <Icon name="plan" size={14} color={c.amber} />;
  return <Dot color={isUnderway(state) ? c.amberDot : c.inkMuted} size={6} />;
}

/** Asks how the rows are doing while somebody can see them and one of them is not done, or its topic went on. */
function useSpawns(
  helpers: readonly Helper[],
  topics: readonly Child[],
  session: string,
  runId: string | undefined,
  watching: boolean,
) {
  const [heard, setHeard] = useState<SpawnStatus[] | null>(null);
  /** Goes up when something may go on again, so asking has to. */
  const [round, setRound] = useState(0);
  const latest = useRef(heard);
  /** The last round that got an answer. */
  const answered = useRef(0);
  const current = useRef(topics);
  /** The topics when the rows were last asked about. */
  const before = useRef(statesOf(topics));
  const count = helpers.length;
  useEffect(() => {
    current.current = topics;
  }, [topics]);
  useEffect(() => {
    if (!watching || !session || !runId) return;
    const known = latest.current;
    if (answered.current === round && known && known.length >= count && nextAsk(known, 0) === null) return;
    let failures = 0;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const ask = async () => {
      before.current = statesOf(current.current);
      const next = await loadChatSpawns(session, runId);
      // A newer round is asking; this answer may be older than its own.
      if (!alive) return;
      if (next) {
        latest.current = next;
        answered.current = round;
        setHeard(next);
      }
      failures = next ? 0 : failures + 1;
      const wait = nextAsk(latest.current, failures);
      if (wait !== null) timer = setTimeout(() => void ask(), wait);
    };
    void ask();
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [watching, session, runId, count, round]);
  useEffect(() => {
    if (!watching) return;
    const { moved, seen } = followTopics(heard, before.current, topics);
    before.current = seen;
    if (moved) setRound((n) => n + 1);
  }, [watching, heard, topics]);
  const items = useMemo(() => spawnRows(helpers, heard), [helpers, heard]);
  return { items, again: useCallback(() => setRound((n) => n + 1), []) };
}

const Duration = ({ ms }: { ms: number }) => {
  const text = formatTraceDuration(ms);
  return text ? (
    <Txt size="small" tone="inkMuted" style={styles.digits}>
      {text}
    </Txt>
  ) : null;
};
/** Only this counts the seconds, not the whole list. */
const Ticking = ({ since }: { since: number }) => <Duration ms={useNow(1000) - since} />;
function Elapsed({ item, ticks }: { item: SpawnStatus; ticks: boolean }) {
  if (!item.startedAt) return null;
  if (item.finishedAt > 0) return <Duration ms={item.finishedAt - item.startedAt} />;
  if (!isUnderway(item.state)) return null;
  return ticks ? <Ticking since={item.startedAt} /> : <Duration ms={Date.now() - item.startedAt} />;
}

type Asked = { state: "asked" | "failed" | "done"; what: "stop" | "retry" };

/** What one reply handed out: how each piece of work is doing, and the way to its topic. */
export function SubagentList({
  helpers,
  topics,
  session,
  runId,
  data,
  canStop,
  onOpen,
}: {
  helpers: Helper[];
  /** The child topics of this chat. */
  topics: readonly Child[];
  session: string;
  runId?: string;
  data: Snapshot | null;
  canStop: boolean;
  onOpen: (r: Route) => void;
}): ReactNode {
  const c = useTheme();
  const reachable = useReachable();
  const watching = !useContext(Resting) && reachable;
  const { items, again } = useSpawns(helpers, topics, session, runId, watching);
  const mounted = useMounted();
  const [asked, setAsked] = useState<Record<string, Asked | undefined>>({});

  const act = async (item: SpawnStatus, what: Asked["what"]) => {
    if (asked[item.id]?.state === "asked") return;
    native.haptic("tick");
    setAsked((s) => ({ ...s, [item.id]: { state: "asked", what } }));
    const ok = await (what === "stop" ? stopDispatch : retryDispatch)(item.id);
    if (!mounted.current) return;
    setAsked((s) => ({ ...s, [item.id]: { state: ok ? "done" : "failed", what } }));
    again();
  };
  // After the owner has stepped in, how it goes is known of the topic only.
  const stateOf = (item: SpawnStatus): string =>
    (item.state === "superseded" && topics.find((x) => x.id === item.childId)?.state) || item.state;
  const states = items.map(stateOf);
  const count = (is: (state: string) => boolean) => states.filter(is).length;
  const [running, waiting, done, failed] = [
    count((s) => s === "running" || s === "sending"),
    count((s) => s === "needs_owner"),
    count((s) => s === "completed"),
    count((s) => s === "failed" || s === "not_started"),
  ];
  const summary = [
    t.chat.subagentCount(items.length),
    running > 0 && `${running} ${childState("running")}`,
    waiting > 0 && `${waiting} ${childState("needs_owner")}`,
    done > 0 && `${done} ${childState("completed")}`,
    failed > 0 && `${failed} ${childState("failed")}`,
  ]
    .filter(Boolean)
    .join(" · ");

  const action = (item: SpawnStatus, state: string): ReactNode => {
    const now = asked[item.id];
    // An old record can only be read.
    if (!canStop || !item.childId) return null;
    if (isUnderway(state) && item.state !== "superseded") {
      const label = now?.what === "stop" && now.state === "asked" ? t.chat.stopping : t.chat.stop;
      return <Link label={label} onPress={() => void act(item, "stop")} />;
    }
    if (!canRetry(item.state)) return null;
    if (now?.what === "retry" && now.state !== "failed") {
      return (
        <Txt size="small" tone="inkMuted">
          {now.state === "asked" ? t.common.starting : t.chat.retried}
        </Txt>
      );
    }
    return <Link label={t.common.retry} onPress={() => void act(item, "retry")} />;
  };

  return (
    <Card>
      <View style={local.wrap}>
        <Txt size="small" medium tone="inkSoft" style={local.head}>
          {summary}
        </Txt>
        {items.map((item, i) => {
          const state = states[i] ?? item.state;
          const route = routeOf(item);
          const detail = canRetry(state) ? item.reason || item.latestText : item.latestText || item.reason;
          const now = asked[item.id];
          const hasFailed = now?.state === "failed" && (now.what === "stop" ? isUnderway(state) : canRetry(state));
          return (
            <Press key={item.id} onPress={route ? () => onOpen(route) : undefined} flat>
              {(pressed) => (
                <View
                  style={[
                    local.row,
                    { backgroundColor: pressed ? c.held : c.card },
                    i > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: c.line },
                  ]}
                >
                  <View style={[styles.fill, local.rowMain]}>
                    <View style={[styles.line, local.titleLine]}>
                      <View style={local.mark}>
                        <StateMark state={state} />
                      </View>
                      <Txt size="small" medium lines={2} style={styles.shrink}>
                        {item.title || t.common.untitled}
                      </Txt>
                    </View>
                    <View style={[styles.wrap, local.below]}>
                      {data && item.domain ? <WorkspaceTag data={data} id={item.domain} /> : null}
                      {/* What the computer says nothing about shows no state rather than a wrong one. */}
                      {state !== "unknown" && (
                        <Txt size="small" tone={stateTone(state)}>
                          {childState(state)}
                        </Txt>
                      )}
                      <Elapsed item={item} ticks={watching} />
                      {action(item, state)}
                      {state === "needs_owner" && route && <Link label={t.chat.viewPlan} onPress={() => onOpen(route)} />}
                    </View>
                    {detail ? (
                      <Txt size="small" tone={state === "failed" ? "danger" : "inkSoft"} lines={2} style={local.below}>
                        {detail}
                      </Txt>
                    ) : null}
                    {hasFailed && (
                      <Txt size="small" tone="danger" style={local.below}>
                        {now.what === "stop" ? t.chat.notice.stopFailed : t.chat.retryFailed}
                      </Txt>
                    )}
                  </View>
                  {route && <Icon name="next" size={16} color={c.inkMuted} />}
                </View>
              )}
            </Press>
          );
        })}
      </View>
    </Card>
  );
}

const local = StyleSheet.create({
  wrap: { paddingTop: 6 },
  head: { paddingHorizontal: 14, paddingVertical: 6 },
  row: { flexDirection: "row", alignItems: "center", paddingLeft: 14, paddingRight: 12, paddingVertical: 8, gap: 6 },
  rowMain: { gap: 4 },
  titleLine: { gap: 8 },
  mark: { width: 14, alignItems: "center" },
  below: { paddingLeft: 22 },
});
