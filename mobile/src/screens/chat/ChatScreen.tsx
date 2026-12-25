import { useEffect, useMemo, type ReactNode } from "react";
import { ActivityIndicator, StyleSheet, View } from "react-native";
import { t } from "../../i18n";
import { MAIN, type Message } from "../../logic/chat.ts";
import { Mark } from "../../Mark";
import type { Desk, Route } from "../../nav";
import { useTheme } from "../../theme";
import { Header, IconButton, Link, Note, Txt, styles } from "../../ui";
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
  const c = useTheme();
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
  let blank: ReactNode = null;
  if (!lines.length) {
    if (state.loaded === null) blank = <ActivityIndicator color={c.brand} />;
    else if (state.loaded) {
      blank = (
        <>
          <Mark size={72} happy />
          <Txt size="heading" bold>
            {t.chat.empty}
          </Txt>
        </>
      );
    }
  }
  return (
    <ThreadPage active={active}>
      <Header
        title={isMain ? t.chat.title : state.title || t.chat.newTopic}
        below={!isMain && inbox.data && state.domain !== "all" && <WorkspaceTag data={inbox.data} id={state.domain} />}
        onBack={nav.back}
        right={isMain && <IconButton name="topics" label={t.chat.topics} onPress={openTopics} />}
      />
      {state.loaded === false && (
        <View style={local.note}>
          <Note tone="amber" action={<Link label={t.common.retry} onPress={chat.reload} />}>
            {state.messages.length ? t.common.stale : t.common.loadFailed}
          </Note>
        </View>
      )}
      {lines.length > 0 ? (
        <Thread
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
              />
            ),
          )}
        </Thread>
      ) : (
        <View style={styles.center}>{blank}</View>
      )}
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
        <Notices chat={chat} />
        {adder.above}
        <Waiting chat={chat} />
      </Composer>
    </ThreadPage>
  );
}

const local = StyleSheet.create({
  note: { paddingHorizontal: 16, paddingBottom: 8 },
});
