import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { View } from "react-native";
import { cardState, t } from "../../i18n";
import { isLongRich, type Card, type Delivered, type Snapshot } from "../../logic/model.ts";
import { ownerText, withoutPlan } from "../../logic/session.ts";
import type { Desk, Route } from "../../nav";
import { Fold, Rich } from "../../Rich";
import { TopBar } from "../../Screen";
import { Sheet } from "../../Sheet";
import { SpreadButton } from "../../Spread";
import { Button, IconButton, Link, Note, Section, styles } from "../../ui";
import { useTaskSession, type TaskSession } from "../../useTaskSession";
import { Composer } from "../chat/Composer";
import { Adding, MessageView } from "../chat/MessageView";
import { ThreadBones } from "../chat/ChatScreen";
import { Thread, ThreadPage } from "../chat/Thread";
import { useDecide } from "../decision";
import { FileRow } from "../files/FileRow";
import { WorkspaceTag } from "../Home";
import { PlanBar, PlanSection, PlanWarning, usePlan } from "./Plan";
import { Acceptance, Effect, Files, More, StateLine, TaskTitle } from "./TaskDetails";
import { SendNote, Waiting } from "./Waiting";

type Shown = "task" | "plan";

function SessionState({ card, session, planReady }: { card: Card; session: TaskSession; planReady: boolean }) {
  const phase = session.state.reading?.phase;
  if (session.running) return <StateLine text={t.state.session.running} tone="live" small />;
  if (phase === "failed") return <StateLine text={t.state.session.failed} tone="danger" small />;
  if (planReady) return <StateLine text={t.session.planReady} tone="plain" small />;
  return <StateLine text={phase ? t.state.session[phase] : cardState(card)} tone="plain" small />;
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
  const { nav, canSend } = desk;
  const session = useTaskSession(route, listed, desk, active);
  const { state, card, running, refresh } = session;
  const decide = useDecide(desk, route);
  const [sheet, setSheet] = useState<Shown | null>(null);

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

  const showsPlan = planReady && Boolean(plan.plan?.text);
  const lines = useMemo(() => (showsPlan ? withoutPlan(state.lines) : state.lines), [showsPlan, state.lines]);
  const canTalk = canSend && !running && state.outgoing === null && !deciding && !blockedBy(card, session, canSend);
  const last = lines.at(-1);
  const loading = !state.reading && state.failures === 0;
  const stale = state.failures > (state.reading ? 1 : 0);
  const bar = (
    <TopBar
      title={card.title || t.common.untitled}
      below={
        <View style={styles.line}>
          <SessionState card={card} session={session} planReady={planReady} />
          <WorkspaceTag data={data} id={card.domain} />
        </View>
      }
      onBack={nav.back}
      right={
        <>
          <SpreadButton />
          <IconButton name="info" label={t.session.task} onPress={() => setSheet("task")} />
        </>
      }
    />
  );
  const input = (
    <>
      {stale && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={refresh} />}>
          {state.reading ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {deciding ? (
        <PlanBar view={plan} card={card} session={session} desk={desk} decide={decide} onRead={openPlan} />
      ) : (
        <TalkBar card={card} session={session} desk={desk} />
      )}
    </>
  );
  const thread = (end: number) =>
    loading ? (
      <ThreadBones />
    ) : (
      <Thread jump={jump} end={end}>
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
        {state.outgoing !== null && <Adding key="outgoing" text={state.outgoing} hint={t.session.sending} />}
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
    );
  const close = () => setSheet(null);
  return (
    <>
      <ThreadPage active={active} bar={bar} input={input}>
        {thread}
      </ThreadPage>
      <Sheet open={sheet === "task" && active} onClose={close} tall>
        <TaskSheet card={card} data={data} />
      </Sheet>
      <Sheet open={sheet === "plan" && active && plan.plan !== null} onClose={close} title={t.session.plan} tall>
        {plan.plan && (
          <>
            <PlanWarning plan={plan.plan} />
            <Rich text={plan.plan.text} selectable exact />
          </>
        )}
      </Sheet>
    </>
  );
}
