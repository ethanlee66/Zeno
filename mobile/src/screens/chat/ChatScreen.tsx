import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { useReanimatedKeyboardAnimation } from "react-native-keyboard-controller";
import Animated, { FadeInDown, useAnimatedStyle } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Bones } from "../../Bones";
import { t } from "../../i18n";
import { MAIN, type Message } from "../../logic/chat.ts";
import { isUnderway, type Child } from "../../logic/children.ts";
import { answersOf, latestQuestion } from "../../logic/choice.ts";
import { Mark } from "../../Mark";
import type { Desk, Route } from "../../nav";
import { BAR, TopBar } from "../../Screen";
import { SpreadButton } from "../../Spread";
import { useTheme } from "../../theme";
import { Link, Note, Press, Txt, styles } from "../../ui";
import { useTopics } from "../../topics";
import { useChat } from "../../useChat";
import { WorkspaceTag } from "../Home";
import { useAddFiles } from "./AddFiles";
import { QuestionPanel, questionInput, useQuestions } from "./AskPanel";
import { ChatPlan, PlansFolded, useChatPlans } from "./ChatPlan";
import { Composer } from "./Composer";
import { ModelPicker } from "./ModelPicker";
import { Notices, Waiting } from "./Notices";
import { Thread, ThreadPage } from "./Thread";
import { Adding, MessageView } from "./MessageView";
import { Dictating } from "../../voice/useVoice";

type Line =
  | { key: string; adding: string }
  | { key: string; message: Message; answer: string | null; question: Message | null; last: boolean };

function linesOf(messages: Message[], adding: string[]): Line[] {
  const answers = answersOf(messages);
  const lines = messages.map((message, i): Line => {
    const before = messages[i - 1];
    return {
      key: message.key,
      message,
      answer: answers[i] ?? null,
      question: before?.role === "user" ? before : null,
      last: i === messages.length - 1,
    };
  });
  return [...lines, ...adding.map((text, i) => ({ key: `adding${i}`, adding: text }))];
}

const NO_CHILDREN: Child[] = [];
const LIVE_MS = 5000;
const IDLE_MS = 30_000;

/** Nothing said yet. `onIdea` null: this phone can't send. */
function Blank({ end, onIdea }: { end: number; onIdea: ((text: string) => void) | null }) {
  const c = useTheme();
  const { height } = useReanimatedKeyboardAnimation();
  const lift = useAnimatedStyle(() => ({ transform: [{ translateY: height.value / 2 }] }));
  return (
    <Animated.View style={[StyleSheet.absoluteFill, styles.center, { paddingBottom: end }, lift]}>
      <Mark size={88} happy />
      <Txt size="title" bold>
        {t.chat.empty}
      </Txt>
      {onIdea && (
        <View style={local.ideas}>
          {t.chat.ideas.map((idea, i) => (
            <Animated.View key={idea} entering={FadeInDown.delay(80 + i * 50).duration(320)}>
              <Press onPress={() => onIdea(idea)}>
                {(pressed) => (
                  <View style={[local.idea, { backgroundColor: pressed ? c.held : c.card, boxShadow: c.cardShadow }]}>
                    <Txt medium>{idea}</Txt>
                  </View>
                )}
              </Press>
            </Animated.View>
          ))}
        </View>
      )}
    </Animated.View>
  );
}

/** Before the first answer of the computer. */
export function ThreadBones(): ReactNode {
  const insets = useSafeAreaInsets();
  return (
    <View style={[styles.column, local.bones, { paddingTop: insets.top + BAR + 18 }]}>
      <Bones rows={3} bare />
    </View>
  );
}

export function ChatScreen({
  route,
  desk,
  active,
  online,
}: {
  route: Extract<Route, { kind: "chat" }>;
  desk: Desk;
  active: boolean;
  online: boolean;
}): ReactNode {
  const { inbox, nav, canSend } = desk;
  const chat = useChat(route.id, route.domain ?? "all", online, active);
  const { state } = chat;
  const adder = useAddFiles(chat.tray, chat.files);
  const shown = useMemo(
    () => [...state.older, ...state.messages, ...(state.run ? [state.run.user, state.run.reply] : [])],
    [state.older, state.messages, state.run],
  );
  const lines = useMemo(() => linesOf(shown, state.adding), [shown, state.adding]);

  const [hasLive, setHasLive] = useState(false);
  // What Zeno makes or asks for has its own screen, which reads the list.
  const { reload } = inbox;
  const made = state.run
    ? state.run.reply.helpers.length + state.run.reply.asks.length
    : 0;
  const { topics, reload: readTopics } = useTopics(active, hasLive ? LIVE_MS : IDLE_MS);
  const children = topics?.find((x) => x.id === route.id)?.children ?? NO_CHILDREN;
  const isLive = children.some((x) => isUnderway(x.state));
  useEffect(() => setHasLive(isLive), [isLive]);
  useEffect(() => {
    if (made === 0) return;
    void reload();
    void readTopics();
  }, [made, reload, readTopics]);

  const isMain = route.id === MAIN;
  const listedRef = useRef(false);
  listedRef.current = topics?.some((x) => x.id === route.id) ?? false;
  const hasRun = state.run !== null;
  // Refresh the topic list once a freshly created chat starts or finishes its first turn.
  useEffect(() => {
    if (!active || isMain || listedRef.current) return;
    if (hasRun || state.messages.length > 0) void readTopics();
  }, [active, isMain, hasRun, state.messages.length, readTopics]);
  const canAnswer = canSend && !state.run;
  const openQuestion = useMemo(() => (canAnswer ? latestQuestion(shown) : null), [canAnswer, shown]);
  const questions = useQuestions(
    openQuestion,
    !chat.tray.canSend,
    chat.text,
    chat.setText,
    chat.submit,
  );
  const asked = questionInput(questions);
  const [isDictating, setDictating] = useState(false);
  const writing = isDictating || chat.text.trim() !== "" || chat.files.items.length > 0;
  const plans = useChatPlans(children, writing, !state.run && !asked && state.loaded === true);
  const onDecided = useCallback(() => void readTopics(), [readTopics]);
  const onSend = canSend && !state.run ? chat.send : null;
  const again = (q: Message | null) => (onSend && q ? () => onSend(q.text, q.files) : undefined);
  const bar = (
    <TopBar
      title={isMain ? t.chat.title : state.title || t.chat.newTopic}
      below={!isMain && inbox.data && state.domain !== "all" && <WorkspaceTag data={inbox.data} id={state.domain} />}
      onBack={nav.back}
      right={<SpreadButton />}
    />
  );
  let input = plans.open ? (
    <ChatPlan
      key={plans.open.id}
      child={plans.open}
      plans={plans}
      desk={desk}
      route={route}
      active={active}
      onDecided={onDecided}
    />
  ) : (
    <Composer
      text={chat.text}
      onText={chat.setText}
      placeholder={asked?.placeholder ?? (state.run ? t.chat.addPlaceholder : t.chat.placeholder)}
      running={state.run !== null}
      stopping={state.stopping}
      ready={chat.files.items.length > 0 || asked?.ready}
      held={!chat.tray.canSend}
      onSend={asked ? asked.onSend : () => chat.submit()}
      action={asked?.action}
      onStop={chat.stop}
      blocked={canSend ? null : t.chat.notice.notAllowed}
      left={adder.left}
      model={
        <ModelPicker
          answers="chats"
          current={state.loaded === null && !state.messages.length ? undefined : state.engine}
          picked={state.picked}
          onPick={chat.pickModel}
          disabled={state.run !== null}
        />
      }
      inside={adder.inside}
    >
      {state.loaded === false && (
        <Note tone="amber" action={<Link label={t.common.retry} onPress={chat.reload} />}>
          {state.messages.length ? t.common.stale : t.common.loadFailed}
        </Note>
      )}
      <Notices chat={chat} />
      {adder.above}
      <Waiting chat={chat} />
      <PlansFolded plans={plans} />
      {questions && <QuestionPanel questions={questions} />}
    </Composer>
  );
  // Not around a plan: dictating a change to that one must not put the next one aside.
  if (!plans.open) input = <Dictating value={setDictating}>{input}</Dictating>;
  const thread = (end: number) => {
    if (!lines.length && state.loaded === null) return <ThreadBones />;
    // The page is there from the start, so it knows about a keyboard that is up before the first message.
    return (
      <>
        <Thread
          end={end}
          jump={state.run?.user.key}
          onEarlier={state.earlier === "none" ? undefined : chat.loadEarlier}
          earlier={state.earlier === "loading" || state.earlier === "failed" ? state.earlier : undefined}
        >
          {lines.map((line) =>
            "adding" in line ? (
              <Adding key={line.key} text={line.adding} />
            ) : (
              <MessageView
                key={line.key}
                message={line.message}
                answer={line.answer}
                question={line.question?.text ?? null}
                session={route.id}
                canEdit={canSend}
                onPickReply={canSend ? chat.pickReply : undefined}
                data={inbox.data}
                topics={line.message.helpers.length ? children : undefined}
                asking={questions !== null && line.key === openQuestion?.key}
                onOpen={nav.push}
                onSend={line.last ? onSend : null}
                onAgain={line.last ? again(line.question) : undefined}
                fresh={line.message.key === state.run?.user.key}
              />
            ),
          )}
        </Thread>
        {!lines.length && state.loaded && <Blank end={end} onIdea={onSend} />}
      </>
    );
  };
  return (
    <ThreadPage active={active} bar={bar} input={input}>
      {thread}
    </ThreadPage>
  );
}

const local = StyleSheet.create({
  ideas: { gap: 8, alignItems: "center" },
  idea: { minHeight: 40, borderRadius: 20, paddingHorizontal: 16, justifyContent: "center" },
  bones: { paddingHorizontal: 16 },
});
