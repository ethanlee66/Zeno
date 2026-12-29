import {
  useRef, useState,
  type ClipboardEvent, type ReactNode, type RefObject,
} from "react";
import { AnimatePresence, motion } from "motion/react";
import { Copy, Download, LoaderCircle, Paperclip, X } from "lucide-react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import { FAST_EASE, SPRING_POP } from "../../utils/motion";
import { FileTile, removeBtnClass } from "../AttachmentTile";
import { EditNotice } from "../composer/EditNotice";
import type { EditTarget } from "../composer/messageEdit";
import type { SendAction } from "../composer/sendAction";
import { useOwnEscape } from "../composer/useOwnEscape";
import { ExpiredImage } from "../ExpiredImage";
import { Button, Checkbox, Tooltip } from "../ui";
import {
  CHAT_ATTACH_ACCEPT, formatBytes,
  isReadyAttachment, type AskAttachment, type ComposerAttachment,
} from "./chatAttachments";
import type { ShareSelection } from "./useShareSelection";
import { ZenoComposerBox } from "./ZenoComposerBox";

/** Takes the place of the message box while messages are picked. */
export function ShareBar({ selection, closePanel }: {
  selection: ShareSelection;
  /** Closes a panel open next to the messages; false when there was none. Esc does that first. */
  closePanel?: () => boolean;
}) {
  const { count, allSelected, canSelectAll, exporting, toggleAll, cancel, run } = selection;
  const tt = useT(), t = tt.ask.shareBar;
  const busy = exporting !== null, blocked = count === 0 || busy;
  const ref = useRef<HTMLDivElement>(null);
  useOwnEscape(ref, () => { if (!closePanel?.() && !busy) cancel(); });
  return (
    <motion.div
      ref={ref}
      initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} transition={FAST_EASE}
      className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 rounded-[20px] border border-line-strong bg-surface px-3.5 py-2.5 shadow-[0_1px_2px_rgb(28_25_23_/_0.04)]"
    >
      <div className="flex min-w-0 items-center gap-3">
        <label className={`flex shrink-0 items-center gap-1.5 text-xs font-medium text-ink-2 ${canSelectAll && !busy ? "cursor-pointer" : ""}`}>
          <Checkbox shape="circle" checked={allSelected} onCheckedChange={toggleAll} disabled={!canSelectAll || busy} aria-label={t.selectAll} />
          {t.selectAll}
        </label>
        <span aria-hidden="true" className="h-7 w-px shrink-0 bg-line" />
        <div className="min-w-0 leading-tight">
          <div className="text-sm font-medium text-ink">{t.title}</div>
          <div className="text-xs tabular-nums text-ink-3">{t.selected(count)}</div>
        </div>
      </div>
      <div className="ml-auto flex shrink-0 items-center gap-1.5">
        <Button variant="ghost" size="md" onClick={cancel} disabled={busy}>{tt.common.cancel}</Button>
        <Button variant="secondary" size="md" onClick={() => run("download")} disabled={blocked} loading={exporting === "download"}>
          {exporting !== "download" && <Download className="h-3.5 w-3.5" />}{t.download}
        </Button>
        <Button variant="primary" size="md" onClick={() => run("copy")} disabled={blocked} loading={exporting === "copy"}>
          {exporting !== "copy" && <Copy className="h-3.5 w-3.5" />}{t.copyImage}
        </Button>
      </div>
    </motion.div>
  );
}

export function BubbleThumb({ url, name, className, onOpen }: { url: string; name: string; className: string; onOpen: () => void }) {
  const t = useT().ask.image;
  const [failedUrl, setFailedUrl] = useState<string | null>(null);
  if (failedUrl === url) return <ExpiredImage className={cn(className, "shrink-0")} />;
  return (
    <button type="button" onClick={onOpen} aria-label={t.view(name)} className={cn(className, "shrink-0 overflow-hidden rounded-xl border border-line bg-inset transition hover:opacity-90")}>
      <img src={url} alt={name} loading="lazy" onError={() => setFailedUrl(url)} className="size-full object-cover" />
    </button>
  );
}

export function BubbleFile({ a }: { a: AskAttachment }) {
  const t = useT().ask.image;
  return (
    <Tooltip content={t.downloadFile}>
      <a href={a.url} download={a.name} aria-label={t.downloadFileAria(a.name)} className="flex h-14 w-[220px] max-w-full shrink-0 items-center rounded-xl border border-line bg-surface px-2.5 transition hover:bg-hover-2">
        <FileTile name={a.name} detail={typeof a.size === "number" ? formatBytes(a.size) : t.file} className="w-full" />
      </a>
    </Tooltip>
  );
}

export function LightboxImage({ url, name }: { url: string; name: string }) {
  const [failedUrl, setFailedUrl] = useState<string | null>(null);
  if (failedUrl === url) return <ExpiredImage className="size-40" />;
  return <img src={url} alt={name} onError={() => setFailedUrl(url)} className="max-h-[80vh] max-w-full object-contain" />;
}

function AttachmentStrip({ items, onRemove }: { items: ComposerAttachment[]; onRemove: (key: string) => void }) {
  const t = useT().ask.image;
  if (!items.length) return null;
  return (
    <div className="flex flex-wrap gap-2 px-3 pt-3">
      <AnimatePresence mode="popLayout">
        {items.map((a) => {
          const ready = isReadyAttachment(a), isImage = a.kind === "image";
          return (
            <motion.div
              key={a.key}
              layout
              initial={{ opacity: 0, scale: 0.78 }}
              animate={{ opacity: 1, scale: 1 }}
              exit={{ opacity: 0, scale: 0.72 }}
              transition={SPRING_POP}
              className={cn("relative h-16 shrink-0 overflow-hidden rounded-xl border border-line bg-inset", isImage ? "w-16" : "w-[208px] max-w-full py-2 pr-7 pl-2.5")}
            >
              {isImage ? (
                <>
                  {a.previewUrl && <img src={a.previewUrl} alt={a.name} className={cn("size-full object-cover", !ready && "opacity-60")} />}
                  {!ready && (
                    <div className="absolute inset-0 flex items-center justify-center" aria-label={a.status === "processing" ? t.processing : t.uploadingImage}>
                      <LoaderCircle className="h-4 w-4 animate-spin text-ink-2" />
                    </div>
                  )}
                </>
              ) : (
                <FileTile name={a.name} busy={!ready} detail={ready ? formatBytes(a.size) : t.uploading} hint={ready ? a.meta?.note : undefined} className="h-full" />
              )}
              <Tooltip content={isImage ? t.removeImage : t.removeFile}>
                <button type="button" onClick={() => onRemove(a.key)} aria-label={t.removeAria(a.name)} className={removeBtnClass(isImage)}>
                  <X className="h-3 w-3" />
                </button>
              </Tooltip>
            </motion.div>
          );
        })}
      </AnimatePresence>
    </div>
  );
}

export interface ComposerBoxProps {
  variant: "welcome" | "thread"; value: string; onChange: (next: string) => void;
  /** `alt`: ⌘/Ctrl+Enter, the other way to send during a reply. */
  onSubmit: (alt?: boolean) => void; onStop: () => void; actionOf: (alt: boolean) => SendAction;
  streaming: boolean; placeholder: string;
  edit?: EditTarget; onCancelEdit: () => void; onEditLast: () => boolean;
  inputRef?: RefObject<HTMLTextAreaElement | null>; enginePicker?: ReactNode;
  /** Voice controls placed just left of the send/stop button. */
  rightExtra?: ReactNode;
  attachments: ComposerAttachment[]; onAddFiles: (files: File[]) => void; onRemoveAttachment: (key: string) => void;
}

export function ComposerBox({
  variant, value, onChange, onSubmit, onStop, actionOf, streaming, placeholder,
  edit, onCancelEdit, onEditLast, inputRef, enginePicker, rightExtra,
  attachments, onAddFiles, onRemoveAttachment,
}: ComposerBoxProps) {
  const t = useT().ask.composer;
  const fileRef = useRef<HTMLInputElement>(null);
  const uploading = attachments.some((a) => !isReadyAttachment(a));
  const hasContent = Boolean(value.trim()) || attachments.length > 0;

  function onPaste(e: ClipboardEvent<HTMLTextAreaElement>) {
    const files = Array.from(e.clipboardData.files);
    if (!files.length) return;
    // Screenshots arrive as files only; when the clipboard also carries text, let the text paste through too.
    if (!e.clipboardData.types.includes("text/plain")) e.preventDefault();
    onAddFiles(files);
  }

  return (
    <ZenoComposerBox
      variant={variant}
      value={value}
      onChange={onChange}
      onSubmit={onSubmit}
      placeholder={placeholder}
      hasContent={hasContent}
      canSend={!uploading && hasContent}
      uploading={uploading}
      running={streaming}
      onStop={onStop}
      actionOf={actionOf}
      editing={edit?.kind}
      onEditLast={onEditLast}
      inputRef={inputRef}
      onPaste={onPaste}
      topSlot={
        <>
          {edit && <EditNotice target={edit} onCancel={onCancelEdit} />}
          <AttachmentStrip items={attachments} onRemove={onRemoveAttachment} />
        </>
      }
      leftActions={
        <>
          <input
            ref={fileRef} type="file" accept={CHAT_ATTACH_ACCEPT} multiple hidden
            onChange={(e) => { onAddFiles(Array.from(e.target.files ?? [])); e.target.value = ""; }}
          />
          <Tooltip content={t.attachTip}>
            <button
              type="button" onClick={() => fileRef.current?.click()} aria-label={t.attachAria}
              className="flex size-8 shrink-0 items-center justify-center rounded-full text-ink-2 transition hover:bg-hover-2 hover:text-ink disabled:cursor-default disabled:text-ink-3 disabled:hover:bg-transparent"
            >
              <Paperclip className="h-4 w-4" />
            </button>
          </Tooltip>
          {enginePicker}
        </>
      }
      rightExtra={rightExtra}
    />
  );
}
