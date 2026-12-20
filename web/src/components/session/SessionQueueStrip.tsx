import { Clock, Loader2, Pencil, Play, X } from "lucide-react";
import { useT } from "../../i18n";
import type { SessionQueuedTurnView, SessionQueueView } from "../../types";
import { Tooltip } from "../ui";

export interface SessionQueueStripProps {
  queue: SessionQueueView | null;
  busyId: string | null;
  resuming: boolean;
  onEdit: (item: SessionQueuedTurnView) => void;
  onRemove: (item: SessionQueuedTurnView) => void;
  onResume: () => void;
}

export function SessionQueueStrip({
  queue,
  busyId,
  resuming,
  onEdit,
  onRemove,
  onResume,
}: SessionQueueStripProps) {
  const t = useT();
  const tw = t.todos.workbench;
  const onlyAttLabel = t.ask.queue.onlyAttachments;
  if (!queue || queue.items.length === 0) return null;

  return (
    <div className="border-b border-border-subtle px-3.5 py-2">
      <div className="flex items-center justify-between gap-2">
        <span className="inline-flex items-center gap-1.5 text-xs font-medium tabular-nums text-ink-2">
          <Clock className="h-3.5 w-3.5 shrink-0 text-ink-3" aria-hidden="true" />
          <span>{tw.queueCount(queue.items.length, queue.paused)}</span>
        </span>
        {queue.paused && (
          <button
            type="button"
            disabled={resuming}
            onClick={onResume}
            className="inline-flex h-7 items-center gap-1 rounded-lg bg-inset px-2.5 text-xs font-medium text-ink transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none disabled:opacity-50"
          >
            {resuming ? (
              <Loader2 className="h-3 w-3 animate-spin" aria-hidden="true" />
            ) : (
              <Play className="h-3 w-3 fill-current" aria-hidden="true" />
            )}
            <span>{tw.queueResume}</span>
          </button>
        )}
      </div>
      <ul className="mt-1.5 space-y-1">
        {queue.items.map((item, idx) => {
          const itemBusy = busyId === item.id;
          const attCount = item.attachment_names?.length ?? 0;
          return (
            <li key={item.id} className="flex items-center justify-between gap-2 text-xs text-ink">
              <div className="flex min-w-0 flex-1 items-center gap-1.5">
                <span className="shrink-0 tabular-nums text-ink-3">{idx + 1}.</span>
                <span className="truncate" title={item.text || (attCount > 0 ? onlyAttLabel : "")}>
                  {item.text || (attCount > 0 ? onlyAttLabel : "")}
                </span>
                {attCount > 0 && (
                  <span className="shrink-0 rounded bg-inset px-1.5 py-0.5 text-2xs tabular-nums text-ink-3">
                    {tw.queueAttachmentsCount(attCount)}
                  </span>
                )}
              </div>
              <div className="flex shrink-0 items-center gap-0.5">
                <Tooltip content={tw.queueEditTip}>
                  <button
                    type="button"
                    disabled={itemBusy}
                    onClick={() => onEdit(item)}
                    aria-label={tw.queueEditTip}
                    className="flex size-7 items-center justify-center rounded-lg text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none disabled:opacity-50"
                  >
                    <Pencil className="h-3.5 w-3.5" aria-hidden="true" />
                  </button>
                </Tooltip>
                <Tooltip content={tw.queueRemoveTip}>
                  <button
                    type="button"
                    disabled={itemBusy}
                    onClick={() => onRemove(item)}
                    aria-label={tw.queueRemoveTip}
                    className="flex size-7 items-center justify-center rounded-lg text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none disabled:opacity-50"
                  >
                    <X className="h-3.5 w-3.5" aria-hidden="true" />
                  </button>
                </Tooltip>
              </div>
            </li>
          );
        })}
      </ul>
    </div>
  );
}
