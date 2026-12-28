import { useMemo } from "react";
import { useT } from "../../i18n";
import type { DomainId } from "../../types";
import { previewItemsFromTaskInputs } from "../../utils/filePreviewBus";
import { QueuedMessages, type QueuedMessage } from "../composer/QueuedMessages";
import { queuedInputRefs } from "../todo-workbench/useTodoAttachments";
import type { AgentSessionController } from "./useAgentSession";

/** What the owner wrote while the session works, below its conversation. */
export function SessionQueuedMessages({ domain, session }: { domain: DomainId; session: AgentSessionController }) {
  const t = useT(), { pause, paused } = t.ask.queue;
  const { queue, edit } = session;
  const items = useMemo<QueuedMessage[]>(() => (queue?.items ?? []).map((item) => ({
    id: item.id, text: item.text, at: item.created_at, steering: item.steering,
    files: previewItemsFromTaskInputs(domain, queuedInputRefs(item.inputs, item.attachment_names)),
  })), [domain, queue]);
  const known: Record<string, string> = { cancelled: pause.stopped, failed: pause.error, dispatch_failed: pause.dispatchFailed };
  // Anything else is the error that stopped the queue.
  const note = queue?.pause_reason ? known[queue.pause_reason] ?? queue.pause_reason : paused;
  return (
    <QueuedMessages
      items={items} pausedNote={queue?.paused ? note : undefined} resuming={session.resumingQueue} busyId={session.queueBusyId}
      editingId={edit?.kind === "queued" ? edit.id : undefined}
      sendNowTip={(m) => {
        if (!session.effectiveRunning) return "";
        return session.takesSteer && !m.files.length ? t.ask.composer.steer : t.ask.composer.interrupt;
      }}
      onResume={() => void session.handleQueueResume()} onSendNow={(id) => void session.sendQueuedNow(id)}
      onEdit={session.editQueued} onCancelEdit={session.cancelEdit} onRemove={session.removeQueued} onMove={session.moveQueued}
      className="beautiful-ui"
    />
  );
}
