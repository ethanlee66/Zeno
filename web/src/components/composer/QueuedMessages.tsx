import { useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ArrowDown, ArrowUp, ChevronDown, CornerUpRight, LoaderCircle, Paperclip, Pencil, X, type LucideIcon } from "lucide-react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import { formatStamp } from "../../utils/common";
import { filePreviewBus, type FilePreviewItem } from "../../utils/filePreviewBus";
import { FAST_EASE } from "../../utils/motion";
import { thumbUrlOf } from "../todo-workbench/TodoAttachmentStrip";
import { Button, Tooltip } from "../ui";

export interface QueuedMessage {
  id: string; text: string; at: string; files: FilePreviewItem[];
  /** On its way into the running reply: it can no longer be changed. */
  steering?: boolean;
}

export interface QueuedMessagesProps {
  items: QueuedMessage[];
  /** Why the queue stands still. */
  pausedNote?: string;
  resuming: boolean;
  /** The message a request is running for. */
  busyId: string | null;
  /** The message that is open in the message box. */
  editingId?: string;
  /** What sending this one now does to the running reply; empty when none runs. */
  sendNowTip: (item: QueuedMessage) => string;
  onResume: () => void;
  onSendNow: (id: string) => void;
  onEdit: (id: string) => void;
  onCancelEdit: () => void;
  onRemove: (id: string) => void;
  /** `to`: the new place, from 0. */
  onMove: (id: string, to: number) => void;
  className?: string;
}

/** With more messages than `FOLD_OVER` only the first `FOLDED` are shown. */
const FOLD_OVER = 3;
const FOLDED = 2;

function IconAction({ Icon, label, disabled, onClick }: { Icon: LucideIcon; label: string; disabled: boolean; onClick: () => void }) {
  return (
    <Tooltip content={label}>
      <Button variant="ghost" size="icon-xs" disabled={disabled} onClick={onClick} aria-label={label}><Icon className="h-3.5 w-3.5" aria-hidden="true" /></Button>
    </Tooltip>
  );
}

function QueuedFiles({ files }: { files: FilePreviewItem[] }) {
  const t = useT().todos.workbench;
  const openable = files.filter((f) => f.target);
  return (
    <div className="mb-1.5 flex flex-wrap gap-1.5">
      {files.map((f) => {
        const thumb = thumbUrlOf(f), at = openable.indexOf(f);
        return (
          <button
            key={f.key} type="button" disabled={at < 0} aria-label={t.previewAttachment(f.name)}
            onClick={() => filePreviewBus.open({ items: openable, index: at })}
            className={cn(
              "shrink-0 overflow-hidden rounded-md border border-line bg-inset transition enabled:hover:opacity-85 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
              thumb ? "size-8" : "inline-flex h-8 max-w-[220px] items-center gap-1 px-2 text-xs text-ink-2",
            )}
          >
            {thumb ? <img src={thumb} alt="" className="size-full object-cover" /> : <><Paperclip className="h-3 w-3 shrink-0" aria-hidden="true" /><span className="truncate">{f.name}</span></>}
          </button>
        );
      })}
    </div>
  );
}

/** Messages that wait for the running reply, at the end of the conversation they will continue. */
export function QueuedMessages({
  items, pausedNote, resuming, busyId, editingId, sendNowTip, onResume, onSendNow, onEdit, onCancelEdit, onRemove, onMove, className,
}: QueuedMessagesProps) {
  const tt = useT(), t = tt.ask.queue;
  const [expanded, setExpanded] = useState(false);
  const foldable = items.length > FOLD_OVER;
  const shown = foldable && !expanded ? items.filter((m, i) => i < FOLDED || m.id === editingId) : items;
  const busy = busyId !== null || resuming;
  const first = items.findIndex((m) => !m.steering);
  return (
    <AnimatePresence initial={false}>
      {items.length > 0 && (
        <motion.div key="queue" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={FAST_EASE} className={cn("flex flex-col items-end gap-2", className)}>
          {pausedNote && (
            <div role="status" className="flex max-w-full items-center gap-1 text-xs text-amber-700">
              <span className="min-w-0 break-words">{pausedNote}</span>
              <Button variant="ghost" size="xs" loading={resuming} disabled={busy} onClick={onResume}>{t.resume}</Button>
            </div>
          )}
          <ol className="flex w-full flex-col gap-2">
            <AnimatePresence initial={false}>
              {shown.map((m) => {
                const at = items.indexOf(m), editing = m.id === editingId;
                return (
                  <motion.li key={m.id} initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={FAST_EASE} className="group flex flex-col items-end gap-0.5">
                    <div className={cn(
                      "max-w-[82%] rounded-xl border border-dashed px-3 py-2 text-sm leading-relaxed whitespace-pre-wrap break-words transition-colors",
                      editing ? "border-brand text-ink" : "border-line-strong text-ink-2",
                    )}>
                      {m.files.length > 0 && <QueuedFiles files={m.files} />}
                      {m.text || (m.files.length === 0 ? t.onlyAttachments : null)}
                    </div>
                    <div className="flex h-7 items-center gap-0.5 text-xs text-ink-3">
                      {m.steering ? (
                        <span role="status" className="flex items-center gap-1 px-1"><LoaderCircle className="h-3 w-3 animate-spin" aria-hidden="true" />{tt.ask.steer.inserting}</span>
                      ) : editing ? (
                        <>
                          <span className="px-1">{t.editing}</span>
                          <Button variant="ghost" size="xs" onClick={onCancelEdit}>{tt.common.cancel}</Button>
                        </>
                      ) : (
                        <>
                          <span className="flex items-center gap-0.5 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
                            <time className="px-1 tabular-nums">{formatStamp(m.at)}</time>
                            {items.length > 1 && (
                              <>
                                <IconAction Icon={ArrowUp} label={t.moveUp} disabled={busy || at === first} onClick={() => onMove(m.id, at - 1)} />
                                <IconAction Icon={ArrowDown} label={t.moveDown} disabled={busy || at === items.length - 1} onClick={() => onMove(m.id, at + 1)} />
                              </>
                            )}
                          </span>
                          <Tooltip content={sendNowTip(m)}>
                            <Button variant="ghost" size="xs" loading={busyId === m.id} disabled={busy} onClick={() => onSendNow(m.id)}>
                              {busyId !== m.id && <CornerUpRight className="h-3.5 w-3.5" aria-hidden="true" />}{t.sendNow}
                            </Button>
                          </Tooltip>
                          <IconAction Icon={Pencil} label={t.edit} disabled={busy} onClick={() => onEdit(m.id)} />
                          <IconAction Icon={X} label={t.remove} disabled={busy} onClick={() => onRemove(m.id)} />
                        </>
                      )}
                    </div>
                  </motion.li>
                );
              })}
            </AnimatePresence>
          </ol>
          {foldable && (
            <Button variant="ghost" size="xs" aria-expanded={expanded} onClick={() => setExpanded((v) => !v)}>
              {expanded ? t.showFewer : t.showAll(items.length)}
              <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", expanded && "rotate-180")} aria-hidden="true" />
            </Button>
          )}
        </motion.div>
      )}
    </AnimatePresence>
  );
}
