import type { ReactNode } from "react";
import { t } from "../../i18n";
import { Note } from "../../ui";
import type { Chat } from "../../useChat";
import { QueueCard } from "./QueueCard";

/** Messages waiting for the running reply to end. */
export function Waiting({ chat }: { chat: Chat }): ReactNode {
  const { queue } = chat.state;
  const why = (t.chat.paused as Record<string, string>)[queue.reason];
  return <QueueCard queue={queue} why={why} onResume={chat.resumeQueue} onRemove={chat.removeQueued} />;
}

export function Notices({ chat }: { chat: Chat }): ReactNode {
  const { state } = chat;
  if (state.broken) {
    return <Note tone="amber">{state.run?.id ? t.chat.broken : t.chat.sendingBroken}</Note>;
  }
  if (!state.notice) return null;
  const text = t.chat.notice[state.notice];
  return (
    <Note tone="amber">{state.detail ? `${text}\n${state.detail}` : text}</Note>
  );
}
