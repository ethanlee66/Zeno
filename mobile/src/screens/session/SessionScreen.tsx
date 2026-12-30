import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { cardState, t, toolTitle } from "../../i18n";
import { Icon } from "../../Icons";
import { latestQuestion } from "../../logic/choice.ts";
import { runnerTakesSteer } from "../../logic/engine.ts";
import { isLongRich, isPlanReady, type Card, type Delivered, type Snapshot } from "../../logic/model.ts";
import { ownerText, withLead, withoutPlan, type NextInput } from "../../logic/session.ts";
import { TASK_FILES } from "../../logic/talk.ts";
import { WAITING_STEP } from "../../logic/trace.ts";
import type { Desk, Route } from "../../nav";
import { Fold, Rich } from "../../Rich";
import { TopBar } from "../../Screen";
import { Sheet } from "../../Sheet";
import { SpreadButton } from "../../Spread";
import { useTheme } from "../../theme";
import { Button, IconButton, Link, Note, Press, Section, Txt, styles } from "../../ui";
import type { ChildView } from "../../useChild";
import { useTaskSession, type TaskSession } from "../../useTaskSession";
import { useAddFiles } from "../chat/AddFiles";
import { QuestionPanel, questionInput, useQuestions, type Questions } from "../chat/AskPanel";
import { Composer } from "../chat/Composer";
import { Adding, MessageView } from "../chat/MessageView";
import { ThreadBones } from "../chat/ChatScreen";
import { ModelPicker } from "../chat/ModelPicker";
import { Thread, ThreadPage } from "../chat/Thread";
import { useDecide } from "../decision";
import { FileRow } from "../files/FileRow";
import { WorkspaceTag } from "../Home";
import { ChildNote, SourceLink } from "./ChildParts";
import { PlanBar, PlanSection, PlanSheet, usePlan } from "./Plan";
import { Acceptance, Effect, Files, More, StateLine, TaskTitle } from "./TaskDetails";
import { SendNote, Waiting } from "./Waiting";
import { Dictating } from "../../voice/useVoice";

function SessionState({ card, session, planReady }: { card: Card; session: TaskSession; planReady: boolean }) {
  const phase = session.state.reading?.phase;
  if (session.running) {
    if (session.state.reading?.waiting) return <StateLine text={toolTitle(WAITING_STEP)} tone="amber" small />;
    if (card.designPhase === "design") return <StateLine text={t.session.planWriting} tone="live" small />;
    if (card.designPhase === "dispatching") return <StateLine text={t.session.planDispatching} tone="live" small />;
    return <StateLine text={t.state.session.running} tone="live" small />;
  }
  if (phase === "failed" || (!phase && (card.sessionStatus === "failed" || card.sessionStatus === "error"))) {
    return <StateLine text={t.state.session.failed} tone="danger" small />;
  }
  if (phase === "cancelled" || (!phase && card.sessionStatus === "cancelled")) {
    return <StateLine text={t.state.session.cancelled} tone="plain" small />;
  }
  if (planReady) return <StateLine text={t.session.planReady} tone="amber" small />;
  if (phase === "completed") return <StateLine text={t.state.session.completed} tone="done" small />;
  return <StateLine text={phase ? t.state.session[phase] : cardState(card)} tone="plain" small />;
}

/** Predicted next owner message above the composer: tap to send, or tap edit to refine first. */
function NextSuggestion({
  next,
  onSend,
  onEdit,
}: {
  next: NextInput;
  onSend: () => void;
  onEdit: () => void;
}) {
  const c = useTheme();
  const bg = next.release ? c.amberTint : c.card;
  const border = next.release ? c.amberDot : c.line;
  const ink = next.release ? "amber" : "ink";
  const iconColor = next.release ? c.amber : c.inkSoft;
  return (
    <View style={local.nextRow}>
      <Press onPress={onSend} style={styles.shrink}>
        {(pressed) => (
          <View
            style={[
              styles.line,
              local.nextChip,
              { backgroundColor: pressed ? c.held : bg, borderColor: border },
            ]}
          >
            <Icon name={next.release ? "warn" : "send"} size={15} color={iconColor} />
            <Txt size="small" medium tone={ink} lines={2} style={styles.shrink}>
              {next.text}
            </Txt>
          </View>
        )}
      </Press>
      <Press label={t.session.nextEdit} onPress={onEdit}>
        {(pressed) => (
          <View
            style={[
              local.nextEdit,
              { backgroundColor: pressed ? c.held : c.card, borderColor: c.line },
            ]}
          >
            <Icon name="edit" size={16} color={c.inkSoft} />
          </View>
        )}
      </Press>
    </View>
  );
}

function TaskSheet({ card, data, onTodo }: { card: Card; data: Snapshot; onTodo: (() => void) | null }) {
  const [open, setOpen] = useState(false);
  const text = ownerText(card.prompt, false);
  return (
    <>
      <TaskTitle card={card} data={data} />
      {onTodo && <Button label={t.session.openTodo} onPress={onTodo} />}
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
function blockedBy(card: Card, readOnly: boolean, canSend: boolean): string | null {
  if (readOnly) return t.session.readOnly;
  if (!canSend) return t.session.notice.notAllowed;
  if (card.reclaimed) return t.session.reclaimed;
  return card.status === "failed" && !card.todoId ? t.session.notStarted : null;
}

function TalkBar({
  card,
  session,
  blocked,
  questions,
  children,
}: {
  card: Card;
  session: TaskSession;
  blocked: string | null;
  questions: Questions | null;
  children?: ReactNode;
}) {
  const { running, state, tray } = session;
  const adder = useAddFiles(tray, session.files);
  const hasFiles = session.files.items.length > 0;
  const asked = questionInput(questions);
  const canSteer = running && !hasFiles && (!card.engine?.runnerId || runnerTakesSteer(card.engine.runnerId));
  const isFree = !running && !blocked && !questions && state.outgoing === null && state.queue.items.length === 0;
  const next = isFree && !hasFiles && !session.text.trim() ? (state.reading?.next ?? null) : null;
  return (
    <Composer
      text={session.text}
      onText={session.setText}
      placeholder={asked?.placeholder ?? (canSteer ? t.session.steerPlaceholder : running ? t.session.later : t.session.placeholder)}
      running={running}
      stopping={state.stopping}
      ready={hasFiles || asked?.ready}
      held={state.outgoing !== null || !tray.canSend}
      onSend={asked ? asked.onSend : () => session.submit()}
      action={asked?.action}
      onStop={session.stop}
      blocked={blocked}
      left={adder.left}
      inside={adder.inside}
      model={
        <ModelPicker
          answers="tasks"
          current={session.goesOn ? (card.engine ?? undefined) : null}
          picked={state.picked}
          onPick={session.pickModel}
          canFollow={card.todoId !== null}
          only={card.todoId === null ? (card.engine?.runnerId ?? "unknown") : undefined}
          disabled={running || state.outgoing !== null}
        />
      }
    >
      {children}
      <SendNote session={session} />
      {adder.above}
      {!blocked && <Waiting session={session} />}
      {next && (
        <NextSuggestion
          next={next}
          onSend={() => session.sendSuggested(next.text)}
          onEdit={() => session.setText(next.text)}
        />
      )}
      {questions && <QuestionPanel questions={questions} />}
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
  child,
  readOnly = false,
  onMoved,
}: {
  route: Route;
  desk: Desk;
  data: Snapshot;
  listed: Card;
  active: boolean;
  /** The child topic it belongs to. */
  child?: ChildView;
  /** An old record: it is only looked at. */
  readOnly?: boolean;
  onMoved: (id: string) => void;
}): ReactNode {
  const { nav, canSend } = desk;
  const session = useTaskSession(listed, desk, active, onMoved);
  const { state, card, running, refresh, send, submit, setText } = session;
  const decide = useDecide(desk, route);
  const [sheet, setSheet] = useState(false);
  const page = child?.page ?? null;
  const reloadChild = child?.reload;

  const readingPhase = state.reading?.phase;
  const planReady =
    !readOnly
    && isPlanReady({ ...card, running })
    && readingPhase !== "failed"
    && readingPhase !== "cancelled";
  const plan = usePlan(card, card.updatedAt, planReady);
  const { close: closePlan } = plan;
  const deciding = planReady || decide.stage !== "idle";
  // Swapping the input would drop a dictation, so that waits until its text is in.
  const [isDictating, setDictating] = useState(false);
  const [asksPlan, setAsksPlan] = useState(deciding);
  if (!isDictating && asksPlan !== deciding) setAsksPlan(deciding);
  const { verdict, clear } = decide;
  useEffect(() => {
    // What became of this plan says nothing about the next one.
    if (!deciding) clear();
    // `clear` is new on every render.
  }, [deciding]);
  useEffect(() => {
    if (!verdict) return;
    setSheet(false);
    closePlan();
    refresh();
    void reloadChild?.();
  }, [verdict, refresh, closePlan, reloadChild]);

  const jump = useJump(route, state.sent);
  useEffect(() => {
    if (!jump) return;
    setSheet(false);
    closePlan();
    refresh();
  }, [jump, refresh, closePlan]);

  const showsPlan = planReady && Boolean(plan.plan?.text);
  // A to-do's session may have begun before Zeno was asked.
  const lead = page && !page.child.isTodo ? (page.dispatches[0]?.message ?? null) : null;
  const lines = useMemo(() => {
    const all = withLead(state.lines, lead);
    return showsPlan ? withoutPlan(all) : all;
  }, [showsPlan, state.lines, lead]);
  const blocked = blockedBy(card, readOnly, canSend);
  const isOpen = !running && !deciding && !blocked;
  const last = lines.at(-1);
  const lastMessage = isOpen ? last?.message : undefined;
  const asked = useMemo(() => (lastMessage ? latestQuestion([lastMessage]) : null), [lastMessage]);
  const questions = useQuestions(
    asked,
    state.outgoing !== null || !session.tray.canSend,
    session.text,
    setText,
    submit,
  );
  const canTalk = isOpen && state.outgoing === null;
  const loading = !state.reading && state.failures === 0;
  const stale = state.failures > (state.reading ? 1 : 0);
  const bar = (
    <TopBar
      title={page?.child.title || card.title || t.common.untitled}
      taps={page !== null}
      below={
        <View style={styles.line} pointerEvents="box-none">
          <SessionState card={card} session={session} planReady={planReady} />
          <WorkspaceTag data={data} id={card.domain} />
          {page && <SourceLink child={page.child} nav={nav} />}
        </View>
      }
      onBack={nav.back}
      right={
        <>
          <SpreadButton />
          <IconButton name="info" label={t.session.task} onPress={() => setSheet(true)} />
        </>
      }
    />
  );
  let input = (
    <>
      {stale && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={refresh} />}>
          {state.reading ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      {asksPlan ? (
        <PlanBar
          view={plan}
          at={card}
          title={page?.child.title || card.title || t.common.untitled}
          text={session.text}
          setText={setText}
          desk={desk}
          decide={decide}
          onLater={nav.back}
        />
      ) : (
        <TalkBar card={card} session={session} blocked={blocked} questions={questions}>
          {page && (
            <ChildNote
              page={page}
              canSend={canSend}
              running={running}
              onDone={async () => {
                refresh();
                await reloadChild?.();
              }}
            />
          )}
        </TalkBar>
      )}
    </>
  );
  input = <Dictating value={setDictating}>{input}</Dictating>;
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
            session={state.reading?.sessionId ?? ""}
            canEdit={canSend && !readOnly}
            onPickReply={canSend && !readOnly ? session.pickReply : undefined}
            data={data}
            onOpen={nav.push}
            asking={line === last && questions !== null}
            onSend={canTalk && line === last ? send : null}
          />
        ))}
        {state.outgoing !== null && (
          <Adding key="outgoing" {...state.outgoing} session={TASK_FILES} hint={t.session.sending} />
        )}
        {planReady && <PlanSection key="plan" view={plan} />}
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
  const { todoId } = card;
  const openTodo = () => {
    setSheet(false);
    if (todoId) nav.push({ kind: "todo", id: todoId, domain: card.domain });
  };
  return (
    <>
      <ThreadPage active={active} bar={bar} input={input}>
        {thread}
      </ThreadPage>
      <Sheet open={sheet && active} onClose={() => setSheet(false)} tall>
        <TaskSheet card={card} data={data} onTodo={todoId && !readOnly ? openTodo : null} />
      </Sheet>
      <PlanSheet view={plan} active={active} />
    </>
  );
}

const local = StyleSheet.create({
  nextRow: { flexDirection: "row", alignItems: "center", gap: 6 },
  nextChip: {
    gap: 8,
    minHeight: 38,
    paddingHorizontal: 12,
    paddingVertical: 7,
    borderRadius: 19,
    borderCurve: "continuous",
    borderWidth: StyleSheet.hairlineWidth,
  },
  nextEdit: {
    width: 38,
    height: 38,
    borderRadius: 19,
    borderCurve: "continuous",
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
});
