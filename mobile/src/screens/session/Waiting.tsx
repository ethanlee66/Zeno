import type { ReactNode } from "react";
import { t } from "../../i18n";
import { Note } from "../../ui";
import type { TaskSession } from "../../useTaskSession";
import { QueueCard } from "../chat/QueueCard";

/** Messages of the to-do that wait for the running turn to end. */
export function Waiting({ session }: { session: TaskSession }): ReactNode {
  const { queue } = session.state;
  // Anything but a known reason is the computer's own message about why sending failed.
  const why = t.session.paused[queue.reason] ?? [t.session.held, queue.reason].filter(Boolean).join("\n");
  return <QueueCard queue={queue} why={why} onResume={session.resumeQueue} onRemove={session.removeQueued} />;
}

export function SendNote({ session }: { session: TaskSession }): ReactNode {
  const { notice, detail } = session.state;
  if (!notice) return null;
  return <Note tone="amber">{[t.session.notice[notice], detail].filter(Boolean).join("\n")}</Note>;
}
