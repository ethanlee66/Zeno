import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { ActivityIndicator, BackHandler, ScrollView, StyleSheet, View } from "react-native";
import { cardState, t } from "../../i18n";
import { Icon } from "../../Icons";
import { isLongRich, type Card, type Delivered, type Snapshot } from "../../logic/model.ts";
import { ownerText, withoutPlan } from "../../logic/session.ts";
import type { Desk, Route } from "../../nav";
import { Fold, Rich } from "../../Rich";
import { useTheme } from "../../theme";
import { Button, Header, Link, Note, Press, Section, Txt, styles } from "../../ui";
import { useTaskSession, type TaskSession } from "../../useTaskSession";
import { Composer } from "../chat/Composer";
import { Adding, MessageView } from "../chat/MessageView";
import { Thread, ThreadPage } from "../chat/Thread";
import { useDecide } from "../decision";
import { FileRow } from "../files/FileRow";
import { WorkspaceTag } from "../Home";
import { PlanBar, PlanSection, PlanWarning, usePlan } from "./Plan";
import { Acceptance, Effect, Files, More, StateLine, TaskTitle } from "./TaskDetails";
import { SendNote, Waiting } from "./Waiting";

type Sheet = "task" | "plan";

function SessionState({ card, session, planReady }: { card: Card; session: TaskSession; planReady: boolean }) {
  const phase = session.state.reading?.phase;
  if (session.running) return <StateLine text={t.state.session.running} tone="live" />;
  if (phase === "failed") return <StateLine text={t.state.session.failed} tone="danger" />;
  if (planReady) return <StateLine text={t.session.planReady} tone="plain" />;
  return <StateLine text={phase ? t.state.session[phase] : cardState(card)} tone="plain" />;
}

function SheetButton({ sheet, onPress }: { sheet: Sheet | null; onPress: () => void }) {
  const c = useTheme();
  return (
    <Press onPress={onPress} expanded={sheet !== null}>
      <View style={[styles.line, local.sheetButton]}>
        <Txt size="small" tone="inkMuted" medium>
          {sheet === "plan" ? t.session.plan : t.session.task}
        </Txt>
        <View style={sheet !== null && local.turned}>
          <Icon name="down" size={16} color={c.inkMuted} />
        </View>
      </View>
    </Press>
  );
}

function TaskSheet({ card, data }: { card: Card; data: Snapshot }) {
  const [open, setOpen] = useState(false);
  const text = ownerText(card.prompt, false);
  return (
    <>
      <TaskTitle card={card} data={data} />
      <Effect card={card} />
      <Acceptance card={card} />
      <Files card={card} data={data} />
      <Section label={t.task.prompt}>
        <Fold closed={!open && isLongRich(text)} onOpen={() => setOpen(true)}>
          <Rich text={text} exact />
        </Fold>
      </Section>
      <More card={card} />
    </>
  );
}

const filePath = (card: Card, file: Delivered): string =>
  `/api/deliverables/${encodeURIComponent(card.domain)}/${encodeURIComponent(card.id)}/${file.index}`;

/** Why the owner can't write here, if so. */
function blockedBy(card: Card, session: TaskSession, canSend: boolean): string | null {
  if (!canSend) return t.session.notice.notAllowed;
  if (card.reclaimed) return t.session.reclaimed;
  if (card.todoId) return null;
  if (session.running) return t.session.afterEnd;
  return card.status === "failed" ? t.session.notStarted : null;
}

function TalkBar({ card, session, desk }: { card: Card; session: TaskSession; desk: Desk }) {
  const { running, state } = session;
  const blocked = blockedBy(card, session, desk.canSend);
  // Without a to-do nothing can wait in line: only stopping is possible until the task has ended.
  const onlyStop = desk.canSend && running && blocked !== null;
  return (
    <Composer
      text={session.text}
      onText={session.setText}
      placeholder={running ? t.session.later : t.session.placeholder}
      running={running}
      stopping={state.stopping}
      held={state.outgoing !== null}
      onSend={session.submit}
      onStop={session.stop}
      blocked={blocked}
    >
      <SendNote session={session} />
      {desk.canSend && <Waiting session={session} />}
      {onlyStop && <Button label={t.session.stop} busy={state.stopping} onPress={session.stop} />}
    </Composer>
  );
}

/** Goes to the newest text when the task is opened once more, e.g. from its notification, and after sending. */
function useJump(route: Route, sent: number): string | undefined {
  const [opened, setOpened] = useState(0);
  const last = useRef(route);
  useEffect(() => {
    if (last.current === route) return;
    last.current = route;
    setOpened((n) => n + 1);
  }, [route]);
  return opened + sent > 0 ? `${opened}/${sent}` : undefined;
}

/** A started task: what was said and done, and the owner's part in it. */
export function SessionScreen({
  route,
  desk,
  data,
  listed,
  active,
}: {
  route: Extract<Route, { kind: "card" }>;
  desk: Desk;
  data: Snapshot;
  listed: Card;
  active: boolean;
}): ReactNode {
  const c = useTheme();
  const { nav, canSend } = desk;
  const session = useTaskSession(route, listed, desk, active);
  const { state, card, running, refresh } = session;
  const decide = useDecide(desk, route);
  const [sheet, setSheet] = useState<Sheet | null>(null);

  const planReady = card.designPhase === "design_ready" && !running;
  const plan = usePlan(card, planReady);
  const deciding = planReady || decide.stage !== "idle";
  const openPlan = () => {
    plan.markRead();
    setSheet("plan");
  };
  const { verdict, clear } = decide;
  useEffect(() => {
    // What became of this plan says nothing about the next one.
    if (!deciding) clear();
    // `clear` is new on every render.
  }, [deciding]);
  useEffect(() => {
    if (!verdict) return;
    setSheet(null);
    refresh();
  }, [verdict, refresh]);

  const jump = useJump(route, state.sent);
  useEffect(() => {
    if (!jump) return;
    setSheet(null);
    refresh();
  }, [jump, refresh]);

  const covered = sheet !== null;
  useEffect(() => {
    if (!covered || !active) return;
    const sub = BackHandler.addEventListener("hardwareBackPress", () => {
      setSheet(null);
      return true;
    });
    return () => sub.remove();
  }, [covered, active]);

  const showsPlan = planReady && Boolean(plan.plan?.text);
  const lines = useMemo(() => (showsPlan ? withoutPlan(state.lines) : state.lines), [showsPlan, state.lines]);
  const canTalk = canSend && !running && state.outgoing === null && !deciding && !blockedBy(card, session, canSend);
  const last = lines.at(-1);
  const loading = !state.reading && state.failures === 0;
  const stale = state.failures > (state.reading ? 1 : 0);
  return (
    <ThreadPage active={active}>
      <Header
        title={card.title || t.common.untitled}
        below={<WorkspaceTag data={data} id={card.domain} />}
        onBack={covered ? () => setSheet(null) : nav.back}
      />
      <View style={[styles.line, local.bar, { borderBottomColor: c.line }]}>
        <View style={styles.fill}>
          <SessionState card={card} session={session} planReady={planReady} />
        </View>
        <SheetButton sheet={sheet} onPress={() => setSheet(covered ? null : "task")} />
      </View>
      {stale && (
        <View style={local.note}>
          <Note tone="amber" action={<Link label={t.common.retry} onPress={refresh} />}>
            {state.reading ? t.common.stale : t.common.loadFailed}
          </Note>
        </View>
      )}
      <View style={styles.fill}>
        <View style={styles.fill} importantForAccessibility={covered ? "no-hide-descendants" : "auto"}>
          {loading ? (
            <View style={styles.center}>
              <ActivityIndicator color={c.brand} />
            </View>
          ) : (
            <Thread jump={jump}>
              {lines.map((line) => (
                <MessageView
                  key={line.message.key}
                  message={line.message}
                  answer={line.answer}
                  question={line.question}
                  data={data}
                  onOpen={nav.push}
                  onSend={canTalk && line === last ? session.send : null}
                />
              ))}
              {state.outgoing !== null && (
                <Adding key="outgoing" text={state.outgoing} hint={t.session.sending} />
              )}
              {planReady && <PlanSection key="plan" view={plan} onOpen={openPlan} />}
              {card.status === "failed" && card.lastError ? (
                <Note key="error" tone="danger">
                  {card.lastError}
                </Note>
              ) : null}
              {!running && card.delivery.length > 0 && (
                <Section key="files" label={t.session.files}>
                  {card.delivery.map((f, i) => (
                    <FileRow
                      key={i}
                      name={f.name}
                      size={f.size}
                      path={f.stored ? filePath(card, f) : null}
                      warning={f.secret ? t.session.secret : undefined}
                    />
                  ))}
                </Section>
              )}
            </Thread>
          )}
        </View>
        {covered && (
          <ScrollView
            key={sheet}
            style={[StyleSheet.absoluteFill, { backgroundColor: c.shell }]}
            contentContainerStyle={[styles.content, local.sheet]}
          >
            {sheet === "plan" && plan.plan ? (
              <View style={styles.inset}>
                <PlanWarning plan={plan.plan} />
                <Rich text={plan.plan.text} selectable exact />
              </View>
            ) : (
              <TaskSheet card={card} data={data} />
            )}
          </ScrollView>
        )}
      </View>
      {deciding && (
        <PlanBar view={plan} card={card} session={session} desk={desk} decide={decide} onRead={openPlan} />
      )}
      {!deciding && sheet !== "task" && <TalkBar card={card} session={session} desk={desk} />}
    </ThreadPage>
  );
}

const local = StyleSheet.create({
  bar: { minHeight: 44, paddingHorizontal: 16, borderBottomWidth: StyleSheet.hairlineWidth },
  sheetButton: { gap: 4, minHeight: 44, paddingLeft: 12 },
  turned: { transform: [{ rotate: "180deg" }] },
  note: { paddingHorizontal: 16, paddingTop: 8 },
  sheet: { paddingTop: 14, paddingBottom: 24 },
});
