import { useEffect, useRef, useState, type ReactNode } from "react";
import { View } from "react-native";
import type Animated from "react-native-reanimated";
import type { AnimatedRef } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { approveCard, rejectCard } from "../api";
import { useSession } from "../hooks";
import { cardState, t } from "../i18n";
import {
  canApproveCard,
  cardVersion,
  findCard,
  hasTalk,
  isLongRich,
  isPending,
  isWaiting,
  pendingGroupOf,
  unread,
} from "../logic/model.ts";
import { approveCardVerdict, rejectCardVerdict } from "../logic/results.ts";
import { animateLayout, isReduced } from "../motion";
import type { Desk, Route } from "../nav";
import { Fold, Rich } from "../Rich";
import { BAR, Screen } from "../Screen";
import { Button, Link, Note, Section, Txt, styles } from "../ui";
import { DecideBar, Placeholder, VerdictNote, useDecide, type Decide, type Primary } from "./decision";
import { SessionScreen } from "./session/SessionScreen";
import { Acceptance, Effect, Files, More, StateLine, TaskTitle } from "./session/TaskDetails";

export { StateLine } from "./session/TaskDetails";
type CardRoute = Extract<Route, { kind: "card" }>;

/** The session's own words. */
function Summary({ text }: { text: string }) {
  const [open, setOpen] = useState(false);
  return (
    <Section label={t.task.summary}>
      <Fold
        closed={isLongRich(text) && !open}
        onOpen={() => {
          animateLayout();
          setOpen(true);
        }}
      >
        <Rich text={text} />
      </Fold>
    </Section>
  );
}

/** A task before it starts, and whenever it only has to be read. */
function TaskPage({ route, desk, decide }: { route: CardRoute; desk: Desk; decide: Decide }) {
  const { inbox, nav } = desk;
  const { data } = inbox;
  const insets = useSafeAreaInsets();
  const card = data && findCard(data, route.id);
  const group = data && card && isPending(card) ? pendingGroupOf(data, card) : null;
  const version = card ? cardVersion(card) : null;
  const session = useSession(card, data?.startedAt ?? 0);
  const groupId = group?.id ?? null;
  const redirect = !route.readOnly && groupId !== null;
  const view = useRef<AnimatedRef<Animated.ScrollView> | null>(null);
  const scrollTo = (y: number) => view.current?.current?.scrollTo({ y, animated: !isReduced() });
  const textAt = useRef(0);
  const settled = useRef(decide.stage);
  useEffect(() => {
    // Only the whole group can be decided.
    if (redirect && groupId) nav.replace(route, { kind: "group", id: groupId });
    else if (version && !route.seen) nav.replace(route, { ...route, seen: version });
  }, [redirect, groupId, version, route, nav]);
  useEffect(() => {
    // The new state stands at the top.
    if (settled.current === "done" && decide.stage === "idle") {
      scrollTo(0);
    }
    settled.current = decide.stage;
  }, [decide.stage]);
  if (!data || !card || !version) return <Placeholder desk={desk} gone={t.common.missing} />;

  const waiting = isWaiting(card);
  const decidable = waiting && !route.readOnly && !group;
  const changed = decidable && Boolean(route.seen) && route.seen !== version;
  const long = unread([card], desk.opened).length > 0;
  const phase = card.status === "executed" ? (session?.phase ?? null) : null;
  const stateText = phase ? t.state.session[phase] : cardState(card);
  let stateTone: "live" | "danger" | "plain" = "plain";
  if (card.status === "failed" || phase === "failed") stateTone = "danger";
  else if (phase === "running" || (!phase && card.running) || card.status === "executing") stateTone = "live";
  const read = () => {
    animateLayout();
    desk.markOpened(version);
    setTimeout(() => scrollTo(Math.max(0, textAt.current - insets.top - BAR - 12)), 60);
  };
  const markSeen = () => {
    decide.clear();
    nav.replace(route, { ...route, seen: version });
  };

  let primary: Primary | undefined;
  if (long) {
    primary = { label: t.task.read, soft: true, onPress: read, blocked: changed };
  } else if (!card.waitingInputs) {
    primary = {
      label: t.task.approve,
      blocked: changed || !canApproveCard(card),
      onPress: () => decide.run("approve", t.lock.approvePrompt, () => approveCard(card), approveCardVerdict),
    };
  }

  let footer: ReactNode;
  if (!decidable && decide.stage === "idle") {
    // Opened from its group: reading happens here, the decision there.
    footer = long && route.readOnly ? <Button kind="soft" label={t.task.read} onPress={read} /> : null;
  } else if (decidable && (!desk.canApprove || (!card.hash && !card.waitingInputs))) {
    footer = (
      <Txt tone="inkMuted" style={styles.centerText}>
        {t.task.viewOnly}
      </Txt>
    );
  } else {
    footer = (
      <DecideBar
        decide={decide}
        hint={card.waitingInputs ? t.task.waitingInputs : null}
        reject={t.task.reject}
        primary={primary}
        onReject={() => decide.run("reject", null, () => rejectCard(card), rejectCardVerdict)}
      />
    );
  }

  return (
    <Screen onBack={nav.back} footer={footer} scroll={(v) => (view.current = v)} onRefresh={() => void inbox.reload()}>
      <TaskTitle card={card} data={data} />
      {!waiting && <StateLine text={stateText} tone={stateTone} />}
      {card.status === "failed" && card.lastError ? <Note tone="danger">{card.lastError}</Note> : null}
      {phase === "failed" && session?.error ? <Note tone="danger">{session.error}</Note> : null}
      {changed ? (
        <Note tone="amber" action={<Link label={t.task.seen} onPress={markSeen} />}>
          {t.task.changed}
        </Note>
      ) : (
        <VerdictNote decide={decide} waiting={waiting} desk={desk} />
      )}
      {session?.summary ? <Summary text={session.summary} /> : null}
      <Effect card={card} />
      <Acceptance card={card} />
      <Files card={card} data={data} />
      <View
        onLayout={(e) => {
          textAt.current = e.nativeEvent.layout.y;
        }}
      >
        <Section label={t.task.prompt}>
          <Fold closed={long} onOpen={read}>
            <Rich text={card.prompt} exact />
          </Fold>
        </Section>
      </View>
      <More card={card} />
    </Screen>
  );
}

export function CardScreen({
  route,
  desk,
  active,
}: {
  route: CardRoute;
  desk: Desk;
  active: boolean;
}): ReactNode {
  const { data } = desk.inbox;
  const decide = useDecide(desk, route);
  const card = data && findCard(data, route.id);
  // The approval first plays to its end.
  const talks = card && hasTalk(card) && !route.readOnly && decide.stage === "idle";
  if (data && talks) return <SessionScreen route={route} desk={desk} data={data} listed={card} active={active} />;
  return <TaskPage route={route} desk={desk} decide={decide} />;
}
