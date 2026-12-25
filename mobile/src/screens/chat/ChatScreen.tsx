import { useEffect, useMemo, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { useReanimatedKeyboardAnimation } from "react-native-keyboard-controller";
import Animated, { FadeInDown, useAnimatedStyle } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Bones } from "../../Bones";
import { t } from "../../i18n";
import { MAIN, type Message } from "../../logic/chat.ts";
import { Mark } from "../../Mark";
import type { Desk, Route } from "../../nav";
import { BAR, TopBar } from "../../Screen";
import { SpreadButton } from "../../Spread";
import { useTheme } from "../../theme";
import { IconButton, Link, Note, Press, Txt, styles } from "../../ui";
import { useChat } from "../../useChat";
import { WorkspaceTag } from "../Home";
import { useAddFiles } from "./AddFiles";
import { Composer } from "./Composer";
import { Notices, Waiting } from "./Notices";
import { Thread, ThreadPage } from "./Thread";
import { Adding, MessageView } from "./MessageView";

type Line =
  | { key: string; adding: string }
  | { key: string; message: Message; answer: string | null; question: Message | null; last: boolean };

function linesOf(messages: Message[], adding: string[]): Line[] {
  const lines = messages.map((message, i): Line => {
    const next = messages[i + 1];
    const before = messages[i - 1];
    return {
      key: message.key,
      message,
      answer: next?.role === "user" ? next.text : null,
      question: before?.role === "user" ? before : null,
      last: i === messages.length - 1,
    };
  });
  return [...lines, ...adding.map((text, i) => ({ key: `adding${i}`, adding: text }))];
}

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

  // What Zeno makes or asks for has its own screen, which reads the list.
  const { reload } = inbox;
  const made = state.run
    ? [...state.run.reply.cards, ...state.run.reply.groups, ...state.run.reply.helpers, ...state.run.reply.asks].length
    : 0;
  useEffect(() => {
    if (made > 0) void reload();
  }, [made, reload]);

  const isMain = route.id === MAIN;
  const onSend = canSend && !state.run ? chat.send : null;
  const again = (q: Message | null) => (onSend && q ? () => onSend(q.text, q.files) : undefined);
  const openTopics = () => nav.push({ kind: "topics" });
  const bar = (
    <TopBar
      title={isMain ? t.chat.title : state.title || t.chat.newTopic}
      below={!isMain && inbox.data && state.domain !== "all" && <WorkspaceTag data={inbox.data} id={state.domain} />}
      onBack={nav.back}
      right={
        <>
          <SpreadButton />
          {isMain && <IconButton name="topics" label={t.chat.topics} onPress={openTopics} />}
        </>
      }
    />
  );
  const input = (
    <Composer
      text={chat.text}
      onText={chat.setText}
      placeholder={state.run ? t.chat.addPlaceholder : t.chat.placeholder}
      running={state.run !== null}
      stopping={state.stopping}
      ready={chat.files.items.length > 0}
      held={!chat.tray.canSend}
      onSend={chat.submit}
      onStop={chat.stop}
      blocked={canSend ? null : t.chat.notice.notAllowed}
      left={adder.left}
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
    </Composer>
  );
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
                data={inbox.data}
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
