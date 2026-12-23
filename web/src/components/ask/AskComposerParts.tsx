import {
  useRef, useState,
  type ClipboardEvent, type ReactNode, type RefObject,
} from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  Check, ChevronDown, Copy, CornerDownRight, Download,
  File as FileIcon, FileCode, FileJson, FileSpreadsheet, FileText,
  ImageOff, ListEnd, LoaderCircle, MessageSquarePlus, Paperclip, Presentation, Square, X,
  type LucideIcon,
} from "lucide-react";
import { useT } from "../../i18n";
import type { ChatQueue, ChatQueuePauseReason } from "../../types";
import { cn } from "../../utils/cn";
import { FAST_EASE, SPRING_POP } from "../../utils/motion";
import { Badge, Button, Checkbox, Popover, PopoverContent, PopoverTrigger, Tooltip } from "../ui";
import {
  CHAT_ATTACH_ACCEPT, CHAT_ATTACHMENT_MAX_COUNT, extOf, formatBytes,
  isReadyAttachment, type AskAttachment, type ComposerAttachment,
} from "./chatAttachments";
import type { SteerMode } from "./useAskZeno";
import { ZenoComposerBox } from "./ZenoComposerBox";

export function ShareBar({ count, allSelected, canSelectAll, exporting, onToggleAll, onCancel, onDownload, onCopy }: {
  count: number; allSelected: boolean; canSelectAll: boolean; exporting: "copy" | "download" | null;
  onToggleAll: () => void; onCancel: () => void; onDownload: () => void; onCopy: () => void;
}) {
  const tt = useT(), t = tt.ask.shareBar;
  const busy = exporting !== null, blocked = count === 0 || busy;
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 rounded-[20px] border border-line-strong bg-surface px-3.5 py-2.5 shadow-[0_1px_2px_rgb(28_25_23_/_0.04)]">
      <div className="flex min-w-0 items-center gap-3">
        <label className={`flex shrink-0 items-center gap-1.5 text-xs font-medium text-ink-2 ${canSelectAll && !busy ? "cursor-pointer" : ""}`}>
          <Checkbox shape="circle" checked={allSelected} onCheckedChange={onToggleAll} disabled={!canSelectAll || busy} aria-label={t.selectAll} />
          {t.selectAll}
        </label>
        <span aria-hidden="true" className="h-7 w-px shrink-0 bg-line" />
        <div className="min-w-0 leading-tight">
          <div className="text-sm font-medium text-ink">{t.title}</div>
          <div className="text-xs tabular-nums text-ink-3">{t.selected(count)}</div>
        </div>
      </div>
      <div className="ml-auto flex shrink-0 items-center gap-1.5">
        <Button variant="ghost" size="md" onClick={onCancel} disabled={busy}>{tt.common.cancel}</Button>
        <Button variant="secondary" size="md" onClick={onDownload} disabled={blocked} loading={exporting === "download"}>
          {exporting !== "download" && <Download className="h-3.5 w-3.5" />}{t.download}
        </Button>
        <Button variant="primary" size="md" onClick={onCopy} disabled={blocked} loading={exporting === "copy"}>
          {exporting !== "copy" && <Copy className="h-3.5 w-3.5" />}{t.copyImage}
        </Button>
      </div>
    </div>
  );
}

/** Placeholder for a stored image that is gone (main-session images are swept after 30 days unless still in the window). */
export function ExpiredImage({ className }: { className?: string }) {
  const text = useT().ask.image.expired;
  return (
    <div role="img" aria-label={text} className={cn("flex flex-col items-center justify-center gap-1 rounded-xl border border-dashed border-line bg-inset px-1 text-center text-xs leading-tight text-ink-3", className)}>
      <ImageOff className="h-3.5 w-3.5" />{text}
    </div>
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

const SHEET_EXTS = new Set(["xlsx", "csv", "tsv"]);
const TEXT_EXTS = new Set(["pdf", "docx", "txt", "md", "markdown", "log"]);
const DATA_EXTS = new Set(["json", "yaml", "yml", "toml", "xml", "ini"]);
function fileIconOf(name: string): LucideIcon {
  const ext = extOf(name);
  if (SHEET_EXTS.has(ext)) return FileSpreadsheet;
  if (ext === "pptx") return Presentation;
  if (TEXT_EXTS.has(ext)) return FileText;
  if (DATA_EXTS.has(ext)) return FileJson;
  return ext ? FileCode : FileIcon;
}

/** Compact file tile shared by the composer strip and sent bubbles: type icon, truncated name, size / hint line. */
function FileTile({ name, detail, hint, busy = false, className }: { name: string; detail: string; hint?: string; busy?: boolean; className?: string }) {
  const Icon = fileIconOf(name);
  return (
    <span className={cn("flex min-w-0 items-center gap-2.5", className)}>
      <span className="flex size-9 shrink-0 items-center justify-center rounded-lg border border-line bg-surface text-ink-2">
        {busy ? <LoaderCircle className="h-4 w-4 animate-spin text-ink-3" /> : <Icon className="h-4 w-4" />}
      </span>
      <span className="min-w-0 flex-1 text-left leading-tight">
        <span className="block truncate text-xs font-medium text-ink">{name}</span>
        <span className="mt-0.5 block truncate text-xs text-ink-3">
          {detail}{hint && <span className="text-amber-700/80"> · {hint}</span>}
        </span>
      </span>
    </span>
  );
}

const REMOVE_BTN = "absolute top-1 right-1 flex size-5 items-center justify-center rounded-full bg-stone-900/65 text-white opacity-90 transition hover:bg-stone-900/85";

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
              className={cn("group/att relative h-16 shrink-0 overflow-hidden rounded-xl border border-line bg-inset", isImage ? "w-16" : "w-[208px] max-w-full py-2 pr-7 pl-2.5")}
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
                <button type="button" onClick={() => onRemove(a.key)} aria-label={t.removeAria(a.name)} className={cn(REMOVE_BTN, "group-hover/att:opacity-100")}>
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

/** The server queue (FIFO) above the composer: one row per message with 编辑 / 删除; a paused queue shows why plus 继续发送. */
export function QueueBar({ queue, streaming, action, onEdit, onDelete, onResume }: {
  queue: ChatQueue; streaming: boolean; action: string | null;
  onEdit: (id: string) => void; onDelete: (id: string) => void; onResume: () => void;
}) {
  const tt = useT(), t = tt.ask.queue;
  const pauseText: Record<ChatQueuePauseReason, string> = t.pause;
  const { items, paused } = queue;
  let status = streaming ? t.afterReply : t.soon;
  if (paused) status = (queue.pause_reason && pauseText[queue.pause_reason]) || t.paused;
  return (
    <motion.div
      initial={{ opacity: 0, y: 6 }}
      animate={{ opacity: 1, y: 0 }}
      exit={{ opacity: 0, y: 6 }}
      transition={FAST_EASE}
      className="mb-2 rounded-xl border border-line bg-inset px-3 py-2"
    >
      <div className="flex items-center gap-2.5">
        <Badge tone={paused ? "warn" : "neutral"}>{t.badge(items.length)}</Badge>
        <span className={cn("min-w-0 flex-1 truncate text-xs", paused ? "text-amber-700" : "text-ink-3")}>{status}</span>
        {(paused || !streaming) && (
          <Tooltip content={paused ? t.resumeTip : t.sendNowTip}>
            <Button variant={paused ? "primary" : "secondary"} size="xs" loading={action === "resume"} disabled={action !== null && action !== "resume"} onClick={onResume}>
              {paused ? t.resume : t.sendNow}
            </Button>
          </Tooltip>
        )}
      </div>
      <ol className="mt-1.5 max-h-40 space-y-1 overflow-y-auto">
        {items.map((item, i) => {
          const count = item.attachments?.length ?? item.attachment_ids?.length ?? 0;
          const busy = action === item.id;
          return (
            <li key={item.id} className="flex items-start gap-2 rounded-lg px-1 py-0.5">
              <span className="mt-px w-4 shrink-0 text-right text-xs tabular-nums text-ink-3">{i + 1}</span>
              <div className="min-w-0 flex-1">
                <div className="line-clamp-2 text-xs leading-relaxed whitespace-pre-wrap break-words text-ink-2">{item.text || (count ? t.onlyAttachments : "")}</div>
                {count > 0 && <div className="mt-0.5 inline-flex items-center gap-1 text-xs tabular-nums text-ink-3"><Paperclip className="h-3 w-3" />{t.attachments(count)}</div>}
              </div>
              <div className="flex shrink-0 items-center gap-0.5">
                <Tooltip content={t.editTip}>
                  <Button variant="ghost" size="xs" disabled={action !== null} onClick={() => onEdit(item.id)}>{tt.common.edit}</Button>
                </Tooltip>
                <Button variant="ghost" size="xs" loading={busy} disabled={action !== null && !busy} onClick={() => onDelete(item.id)}>{tt.common.delete}</Button>
              </div>
            </li>
          );
        })}
      </ol>
    </motion.div>
  );
}

const MOD_KEY = typeof navigator === "undefined" || /mac|iphone|ipad|ipod/i.test(navigator.platform || navigator.userAgent || "") ? "⌘" : "Ctrl";
const STEER_MODES: SteerMode[] = ["steer", "queue"];

/** While a reply runs and the composer has content: unified split send control for 插话 / 排队 / 中断改发 / 新话题发送. */
export function StreamingSendControl({
  mode, effectiveAction, supportsLiveSteer, canSend, uploading, compact, onSubmit, onInterruptSend, onModeChange, onSendInNew,
}: {
  mode: SteerMode; effectiveAction: SteerMode; supportsLiveSteer: boolean;
  canSend: boolean; uploading: boolean; compact?: boolean;
  onSubmit: () => void; onInterruptSend: () => void; onModeChange: (next: SteerMode) => void; onSendInNew?: () => void;
}) {
  const t = useT().ask.composer, ts = useT().ask.steer;
  const [open, setOpen] = useState(false);
  const steering = supportsLiveSteer && effectiveAction === "steer";
  const Icon = steering ? CornerDownRight : ListEnd;
  const shortLabel = steering ? ts.steerShort : ts.queue;
  const altTip = supportsLiveSteer
    ? t.altTip(MOD_KEY, mode === "steer" ? ts.queue : ts.steer)
    : t.altTip(MOD_KEY, ts.interruptNow);
  const sendTip = uploading ? t.uploading : steering ? t.steerTip(altTip) : t.queueTip(altTip);

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <div className={cn(
        "inline-flex h-8 shrink-0 items-center overflow-hidden rounded-full transition",
        canSend ? "bg-accent text-[var(--text-on-accent)]" : "bg-hover-2 text-ink-3",
      )}>
        <Tooltip content={sendTip} shortcut={uploading ? undefined : "Enter"} disabled={open}>
          <button
            type="button" disabled={!canSend} onClick={onSubmit} aria-label={steering ? ts.steer : t.queueSend}
            className={cn(
              "inline-flex h-full items-center gap-1 transition active:scale-[0.97] disabled:cursor-default",
              compact ? "pl-2.5 pr-1.5" : "pl-3 pr-2 text-xs font-medium",
              canSend && "hover:bg-black/10",
            )}
          >
            <Icon className="h-3.5 w-3.5 shrink-0" />
            {!compact && <span className="whitespace-nowrap">{shortLabel}</span>}
          </button>
        </Tooltip>
        <span aria-hidden="true" className={cn("h-4 w-px shrink-0", canSend ? "bg-white/25" : "bg-black/10")} />
        <Tooltip content={ts.aria} disabled={open}>
          <PopoverTrigger asChild>
            <button
              type="button" aria-label={ts.aria}
              className={cn(
                "inline-flex h-full items-center justify-center pl-1.5 pr-2 transition",
                canSend ? "hover:bg-black/10" : "hover:bg-black/[0.06]",
                open && (canSend ? "bg-black/15" : "bg-black/[0.08]"),
              )}
            >
              <ChevronDown className="h-3.5 w-3.5 shrink-0" />
            </button>
          </PopoverTrigger>
        </Tooltip>
      </div>
      <PopoverContent align="end" side="top" sideOffset={8} className="w-[280px] max-w-[calc(100vw-24px)] space-y-2 p-2.5">
        <div className="px-1 text-xs font-medium text-stone-500">{ts.title}</div>
        {supportsLiveSteer ? (
          <>
            {STEER_MODES.map((id) => {
              const opt = { id, label: ts[id], description: id === "steer" ? ts.steerDesc : ts.queueDesc };
              const selected = mode === opt.id;
              return (
                <button
                  key={opt.id} type="button" aria-pressed={selected} onClick={() => { setOpen(false); onModeChange(opt.id); }}
                  className={cn("block w-full rounded-lg border p-2.5 text-left transition", selected ? "border-stone-900 bg-stone-900/[0.03] ring-1 ring-stone-900" : "border-stone-200 hover:border-stone-300 hover:bg-stone-50/70")}
                >
                  <div className="flex items-center justify-between gap-2 text-sm font-semibold text-stone-900">
                    <span>{opt.label}{opt.id === "steer" && <span className="ml-1.5 text-xs font-normal text-stone-400">{ts.default}</span>}</span>
                    {selected && <Check className="h-3.5 w-3.5 shrink-0 text-stone-900" />}
                  </div>
                  <p className="mt-1 text-xs leading-relaxed text-stone-500">{opt.description}</p>
                </button>
              );
            })}
            <div className="px-1 text-xs text-stone-400">{ts.hint(MOD_KEY)}</div>
          </>
        ) : (
          <>
            <button
              type="button"
              disabled={!canSend}
              onClick={() => { setOpen(false); onSubmit(); }}
              className="block w-full rounded-lg border border-stone-900 bg-stone-900/[0.03] p-2.5 text-left ring-1 ring-stone-900 transition disabled:opacity-50"
            >
              <div className="flex items-center justify-between gap-2 text-sm font-semibold text-stone-900">
                <span>{ts.queue}<span className="ml-1.5 text-xs font-normal text-stone-400">{ts.default}</span></span>
                <Check className="h-3.5 w-3.5 shrink-0 text-stone-900" />
              </div>
              <p className="mt-1 text-xs leading-relaxed text-stone-500">{ts.queueDesc}</p>
            </button>
            <button
              type="button"
              disabled={!canSend}
              onClick={() => { setOpen(false); onInterruptSend(); }}
              className="block w-full rounded-lg border border-stone-200 p-2.5 text-left transition hover:border-stone-300 hover:bg-stone-50/70 disabled:opacity-50"
            >
              <div className="flex items-center justify-between gap-2 text-sm font-semibold text-stone-900">
                <span>{ts.interruptNow}</span>
              </div>
              <p className="mt-1 text-xs leading-relaxed text-stone-500">{ts.interruptDesc(MOD_KEY)}</p>
            </button>
            <div className="px-1 text-xs text-stone-400">{ts.interruptHint(MOD_KEY)}</div>
          </>
        )}
        {onSendInNew && (
          <div className="border-t border-stone-100 pt-2">
            <button
              type="button" disabled={!canSend}
              onClick={() => { setOpen(false); onSendInNew(); }}
              className="flex w-full items-start gap-2 rounded-lg border border-amber-200/80 bg-amber-50/60 p-2.5 text-left transition hover:bg-amber-50 disabled:cursor-default disabled:opacity-50"
            >
              <MessageSquarePlus className="mt-0.5 h-4 w-4 shrink-0 text-amber-700" />
              <div className="min-w-0">
                <div className="text-sm font-semibold text-stone-900">{t.sendInNew}</div>
                <p className="mt-0.5 text-xs leading-relaxed text-stone-500">{t.sendInNewTip}</p>
              </div>
            </button>
          </div>
        )}
      </PopoverContent>
    </Popover>
  );
}

export interface ComposerBoxProps {
  variant: "welcome" | "thread"; value: string; onChange: (next: string) => void;
  /** `alt`: ⌘/Ctrl+Enter — while a reply runs: toggles steer/queue on live-steer engines, or interrupts & sends on non-live-steer engines. */
  onSubmit: (alt?: boolean) => void; onSendInNew?: () => void; onStop: () => void;
  streaming: boolean; supportsLiveSteer: boolean; compact?: boolean; placeholder: string;
  steerMode: SteerMode; onSteerModeChange: (next: SteerMode) => void;
  inputRef?: RefObject<HTMLTextAreaElement | null>; enginePicker?: ReactNode;
  attachments: ComposerAttachment[]; onAddFiles: (files: File[]) => void; onRemoveAttachment: (key: string) => void;
}

export function ComposerBox({
  variant, value, onChange, onSubmit, onSendInNew, onStop,
  streaming, supportsLiveSteer, compact, placeholder,
  steerMode, onSteerModeChange, inputRef, enginePicker,
  attachments, onAddFiles, onRemoveAttachment,
}: ComposerBoxProps) {
  const t = useT().ask.composer;
  const fileRef = useRef<HTMLInputElement>(null);
  const uploading = attachments.some((a) => !isReadyAttachment(a));
  const hasContent = Boolean(value.trim()) || attachments.length > 0;
  const canSend = !uploading && hasContent;
  const attachFull = attachments.length >= CHAT_ATTACHMENT_MAX_COUNT;
  const effectiveStreamingAction: SteerMode = !supportsLiveSteer || attachments.length > 0 ? "queue" : steerMode;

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
      canSend={canSend}
      streaming={streaming}
      sendTooltip={uploading ? t.uploading : t.send}
      inputRef={inputRef}
      onPaste={onPaste}
      topSlot={<AttachmentStrip items={attachments} onRemove={onRemoveAttachment} />}
      leftActions={
        <>
          <input
            ref={fileRef} type="file" accept={CHAT_ATTACH_ACCEPT} multiple hidden
            onChange={(e) => { onAddFiles(Array.from(e.target.files ?? [])); e.target.value = ""; }}
          />
          <Tooltip content={attachFull ? t.attachFull(CHAT_ATTACHMENT_MAX_COUNT) : t.attachTip}>
            <button
              type="button" onClick={() => fileRef.current?.click()} disabled={attachFull} aria-label={t.attachAria}
              className="flex size-8 shrink-0 items-center justify-center rounded-full text-ink-2 transition hover:bg-hover-2 hover:text-ink disabled:cursor-default disabled:text-ink-3 disabled:hover:bg-transparent"
            >
              <Paperclip className="h-4 w-4" />
            </button>
          </Tooltip>
          {enginePicker}
        </>
      }
      rightActions={
        streaming ? (
          <>
            <Tooltip content={t.stop}>
              <button type="button" onClick={onStop} aria-label={t.stop} className="flex size-8 shrink-0 items-center justify-center rounded-full bg-inset text-ink transition hover:bg-hover active:scale-[0.94]">
                <Square className="h-3.5 w-3.5 fill-current" />
              </button>
            </Tooltip>
            {hasContent && (
              <StreamingSendControl
                mode={steerMode}
                effectiveAction={effectiveStreamingAction}
                supportsLiveSteer={supportsLiveSteer}
                canSend={canSend}
                uploading={uploading}
                compact={compact}
                onSubmit={() => onSubmit(false)}
                onInterruptSend={() => onSubmit(true)}
                onModeChange={onSteerModeChange}
                onSendInNew={onSendInNew}
              />
            )}
          </>
        ) : undefined
      }
    />
  );
}
