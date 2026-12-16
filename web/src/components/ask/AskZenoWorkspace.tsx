import {
  memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState,
  type ClipboardEvent, type DragEvent, type KeyboardEvent, type ReactNode, type RefObject,
} from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  ArrowDown, ArrowUp, ArrowUpRight, BookMarked, Check, ChevronDown, ChevronRight, CircleAlert, ClipboardList, Compass, Copy, CornerDownRight, Download, ExternalLink,
  File as FileIcon, FileCode, FileJson, FileSpreadsheet, FileText, History, ImageOff, ListChecks, ListEnd, LoaderCircle, Maximize2,
  Layers, MessageSquarePlus, Paperclip, Presentation, Share, ShieldAlert, Sparkles, Square, Timer, Wrench, X, type LucideIcon,
} from "lucide-react";
import { settingsSectionRequest } from "../../configBus";
import { DOM_CLS, domStyle, useDomains } from "../../domains";
import type { ActionProposal, ChatPermissionDecision, ChatPermissionMode, ChatQueue, ChatQueuePauseReason, ChatSessionSummary, DomainId, DomainScope, Draft, TaskGroupView, TokenUsage } from "../../types";
import { cn } from "../../utils/cn";
import { errMsg, formatClock, readJsonStorage, useCopyFeedback, writeJsonStorage } from "../../utils/common";
import { EASE_OUT, FAST_EASE, SPRING_POP } from "../../utils/motion";
import type { ToastFn } from "../../utils/useTodoActions";
import { MarkdownBody } from "../MarkdownBody";
import { ZenoLogo } from "../ZenoLogo";
import { SessionApprovalCard } from "../SessionApprovalCard";
import { SaveToObsidianDialog, type SaveToObsidianSource } from "../notes/SaveToObsidianDialog";
import { TaskGroupCard } from "./TaskGroupCard";
import {
  Badge, Button, Checkbox, Collapsible, CopyIcon, Dialog, DialogContent, DialogTitle, Popover, PopoverContent, PopoverTrigger, Select, Tooltip, useConfirm,
  type SelectOption,
} from "../ui";
import { AgentProcessPanel } from "./AgentProcessPanel";
import {
  CHAT_ATTACH_ACCEPT, CHAT_ATTACHMENT_MAX_COUNT, CHAT_IMAGE_MAX_COUNT, attachmentCapError, extOf, formatBytes, imageAttachments,
  isReadyAttachment, type AskAttachment, type ComposerAttachment,
} from "./chatAttachments";
import { choiceReply, chosenOptionId, extractChoice } from "./choice";
import { ChoiceCard, type ChoiceState } from "./ChoiceCard";
import { DraftCard } from "./DraftCard";
import { formatChatPermissionMode } from "./engineDisplay";
import { EnginePicker } from "./EnginePicker";
import { PermissionCard } from "./PermissionCard";
import { SessionSidebar, SessionSwitcher } from "./SessionRail";
import { SpawnCardDrawer, type SpawnCardTarget } from "./SpawnCardDrawer";
import { SubagentGroup, SubagentReport } from "./SubagentGroup";
import { copyImage, downloadImage, eventKindLabel, isShareable, renderShareImage, ShareTooLongError } from "./ShareImage";
import { MAIN_SESSION_ID, type AskMessage, type AskSteer, type AskZenoController, type HandoffResult, type SteerMode } from "./useAskZeno";
import { tr, useT, type Messages } from "../../i18n";
import { formatCompact, formatDuration, formatNumber } from "../../i18n/format";

export interface AskZenoWorkspaceProps {
  controller: AskZenoController;
  mode: "page" | "drawer";
  onClose?: () => void;
  onExpandToPage?: () => void;
  domainScope?: DomainScope;
  onOpenMessage: (domain: DomainId, id: string) => void;
  onToast: ToastFn;
  onTodoChanged?: () => void;
}

const ALL_ICONS = [Compass, ShieldAlert, ClipboardList, ListChecks];
const DOMAIN_ICONS = [ClipboardList, Compass, Sparkles, ListChecks];
const TODO_ICONS = [ListChecks, Sparkles, ShieldAlert, Compass];

function buildSuggestions(t: Messages["ask"]["suggestions"], domain: string, todoId?: string, todoTitle?: string) {
  const l = todoTitle || todoId || "";
  if (todoId) return t.todo.map((s, i) => ({ Icon: TODO_ICONS[i], title: s.title, description: s.description, prompt: s.prompt(l) }));
  const [rows, icons] = domain === "all" ? [t.all, ALL_ICONS] : [t.domain, DOMAIN_ICONS];
  return rows.map((s, i) => ({ Icon: icons[i], ...s }));
}

const formatRunMeta = (m: AskMessage) => [
  m.engine, m.model, m.chatPermissionMode && formatChatPermissionMode(m.chatPermissionMode),
  typeof m.durationSeconds === "number" && m.durationSeconds > 0 && tr().ask.tookSeconds(formatDuration(m.durationSeconds)),
].filter(Boolean).join(" · ");

// Locale-aware (zh-CN: 1.2万 / 2分5秒; en: 1.2K / 2m 5s); see i18n/format.ts.
const fmtTok = (n: number) => formatCompact(n);
const fmtDur = (s: number) => formatDuration(s);

const HEAVY_TURN_TOKENS = 1_000_000;
const fmtInt = (n: number) => formatNumber(n);

/** Tooltip body: a fresh-vs-cached input bar, then label/value rows. */
function RunCostDetail({ u, steps, duration }: { u?: TokenUsage; steps: number; duration?: number }) {
  const t = useT().ask.cost;
  if (!u) return <span>{t.none}</span>;
  const totalIn = u.input_tokens + u.cache_read_tokens + u.cache_write_tokens;
  const pct = (n: number) => (totalIn ? (n / totalIn) * 100 : 0);
  const rows: [string, string][] = [
    [t.freshInput, fmtInt(u.input_tokens)],
    [t.cacheRead, fmtInt(u.cache_read_tokens)],
    ...(u.cache_write_tokens ? [[t.cacheWrite, fmtInt(u.cache_write_tokens)] as [string, string]] : []),
    [t.output, fmtInt(u.output_tokens)],
    ...(u.calls > 1 ? [[t.calls, t.callsValue(u.calls)] as [string, string]] : []),
    ...(steps ? [[t.toolSteps, t.steps(steps)] as [string, string]] : []),
    ...(duration ? [[t.duration, fmtDur(duration)] as [string, string]] : []),
    ...(typeof u.cost_usd === "number" ? [[t.estCost, `$${u.cost_usd.toFixed(2)}`] as [string, string]] : []),
  ];
  return (
    <span className="flex w-52 flex-col gap-1.5 py-0.5">
      <span className="flex items-baseline justify-between">
        <span className="font-semibold">{t.title}</span>
        <span className="tabular-nums text-white/70">{t.totalIn(fmtInt(totalIn))}</span>
      </span>
      {totalIn > 0 && (
        <span className="flex h-1.5 overflow-hidden rounded-full bg-white/15" aria-hidden>
          <span className="bg-sky-300" style={{ width: `${pct(u.input_tokens + u.cache_write_tokens)}%` }} />
          <span className="bg-white/45" style={{ width: `${pct(u.cache_read_tokens)}%` }} />
        </span>
      )}
      <span className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 font-normal">
        {rows.map(([k, v]) => (
          <span key={k} className="contents">
            <span className="flex items-center gap-1.5 text-white/70">
              {k === t.freshInput && <span className="size-1.5 rounded-full bg-sky-300" />}
              {k === t.cacheRead && <span className="size-1.5 rounded-full bg-white/45" />}
              {k}
            </span>
            <span className="text-right tabular-nums">{v}</span>
          </span>
        ))}
      </span>
      {!u.metered && <span className="text-white/60">{t.unmetered}</span>}
    </span>
  );
}

/** Compact per-turn cost pill in the reply footer: input tokens (cache share) · tool steps · duration. */
function RunCost({ m }: { m: AskMessage }) {
  const t = useT().ask.cost;
  const u = m.usage;
  const totalIn = u ? u.input_tokens + u.cache_read_tokens + u.cache_write_tokens : 0;
  const steps = m.toolCalls?.length ?? 0;
  const duration = typeof m.durationSeconds === "number" && m.durationSeconds > 0 ? m.durationSeconds : undefined;
  if (!totalIn && !steps && !duration) return null;
  const cachePct = totalIn && u ? Math.round((u.cache_read_tokens / totalIn) * 100) : 0;
  const heavy = totalIn >= HEAVY_TURN_TOKENS;
  const segs: { key: string; Icon: LucideIcon; text: string; sub?: string }[] = [
    ...(totalIn ? [{ key: "tok", Icon: Layers, text: fmtTok(totalIn), sub: cachePct >= 5 ? t.cache(cachePct) : undefined }] : []),
    ...(steps ? [{ key: "steps", Icon: Wrench, text: t.steps(steps) }] : []),
    ...(duration ? [{ key: "dur", Icon: Timer, text: fmtDur(duration) }] : []),
  ];
  return (
    <Tooltip content={<RunCostDetail u={u} steps={steps} duration={duration} />} side="top">
      <span
        className={cn(
          "inline-flex cursor-default items-center rounded-full border px-2 py-0.5 text-2xs leading-4 tabular-nums transition-colors",
          heavy ? "border-amber-200/80 bg-amber-50 text-amber-700" : "border-line bg-inset text-ink-3 hover:text-ink-2",
        )}
        aria-label={t.aria(segs.map((s) => [s.text, s.sub].filter(Boolean).join(" ")))}
      >
        {segs.map(({ key, Icon, text, sub }, i) => (
          <span key={key} className="inline-flex items-center gap-1">
            {i > 0 && <span className={cn("mx-1.5 h-2.5 w-px", heavy ? "bg-amber-300/70" : "bg-line")} aria-hidden />}
            <Icon className="h-3 w-3 shrink-0 opacity-70" aria-hidden />
            <span>{text}</span>
            {sub && <span className="opacity-60">{sub}</span>}
          </span>
        ))}
      </span>
    </Tooltip>
  );
}

function CopyIconButton({ text, label, className = "" }: { text: string; label?: string; className?: string }) {
  const t = useT().ask;
  const { copied, copy } = useCopyFeedback();
  label ??= t.copyContent;
  return (
    <Tooltip content={label}>
    <button type="button" onClick={() => copy(text)} aria-label={label} className={`inline-flex items-center gap-1 rounded-chip px-1.5 py-1 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink ${className}`}>
      <CopyIcon copied={copied} className="h-3.5 w-3.5" checkClassName="text-green" />
      <span>{copied ? t.copied : t.copy}</span>
    </button>
    </Tooltip>
  );
}

function ShareIconButton({ onClick }: { onClick: () => void }) {
  const label = useT().ask.shareAsImage;
  return (
    <Tooltip content={label}>
      <button type="button" onClick={onClick} aria-label={label} className="inline-flex items-center rounded-chip px-1.5 py-1 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink">
        <Share className="h-3.5 w-3.5" />
      </button>
    </Tooltip>
  );
}

function SaveNoteIconButton({ onClick }: { onClick: () => void }) {
  const label = useT().notes.saveDialog.trigger;
  return (
    <Tooltip content={label}>
      <button type="button" onClick={onClick} aria-label={label} className="inline-flex items-center gap-1 rounded-chip px-1.5 py-1 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink">
        <BookMarked className="h-3.5 w-3.5" aria-hidden="true" />
      </button>
    </Tooltip>
  );
}

function InteractiveZenoButton({ size, busy, label, className, glow, logoClassName }: {
  size: number; busy: boolean; label: string; className: string; glow?: boolean; logoClassName?: string;
}) {
  const [hovered, setHovered] = useState(false);
  const [poke, setPoke] = useState(0);
  return (
    <button type="button" onClick={() => setPoke((n) => n + 1)} onMouseEnter={() => setHovered(true)} onMouseLeave={() => setHovered(false)} aria-label={label} className={className}>
      {glow && <span aria-hidden="true" className="pointer-events-none absolute inset-0 rounded-full bg-[radial-gradient(circle,rgba(246,206,130,0.28)_0%,rgba(246,206,130,0)_72%)]" />}
      <ZenoLogo size={size} busy={busy} hovered={hovered} pokeSignal={poke} className={logoClassName} />
    </button>
  );
}

function ZenoMessageRow({ compact, running = false, as: Tag = "div", animate = false, children }: {
  compact: boolean; running?: boolean; as?: "div" | "article"; animate?: boolean; children: ReactNode;
}) {
  return (
    <Tag className={`flex items-start ${compact ? "gap-2" : "gap-2.5 sm:gap-3"}`} style={animate ? { animation: "fade-up 280ms var(--ease-out-strong) both" } : undefined}>
      <div className="shrink-0 pt-0.5"><ZenoLogo key={running ? "run" : "idle"} size={compact ? 24 : 28} animated={running} busy={running} trackCursor={false} /></div>
      <div className="min-w-0 flex-1">{children}</div>
    </Tag>
  );
}

function ShareBar({ count, allSelected, canSelectAll, exporting, onToggleAll, onCancel, onDownload, onCopy }: {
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
        <span aria-hidden className="h-7 w-px shrink-0 bg-line" />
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
function ExpiredImage({ className }: { className?: string }) {
  const text = useT().ask.image.expired;
  return (
    <div role="img" aria-label={text} className={cn("flex flex-col items-center justify-center gap-1 rounded-xl border border-dashed border-line bg-inset px-1 text-center text-xs leading-tight text-ink-3", className)}>
      <ImageOff className="h-3.5 w-3.5" />{text}
    </div>
  );
}

function BubbleThumb({ url, name, className, onOpen }: { url: string; name: string; className: string; onOpen: () => void }) {
  const t = useT().ask.image;
  const [failedUrl, setFailedUrl] = useState<string | null>(null);
  if (failedUrl === url) return <ExpiredImage className={cn(className, "shrink-0")} />;
  return (
    <button type="button" onClick={onOpen} aria-label={t.view(name)} className={cn(className, "shrink-0 overflow-hidden rounded-xl border border-line bg-inset transition hover:opacity-90")}>
      <img src={url} alt={name} loading="lazy" onError={() => setFailedUrl(url)} className="size-full object-cover" />
    </button>
  );
}

function BubbleFile({ a }: { a: AskAttachment }) {
  const t = useT().ask.image;
  return (
    <Tooltip content={t.downloadFile}>
      <a href={a.url} download={a.name} aria-label={t.downloadFileAria(a.name)} className="flex h-14 w-[220px] max-w-full shrink-0 items-center rounded-xl border border-line bg-surface px-2.5 transition hover:bg-hover-2">
        <FileTile name={a.name} detail={typeof a.size === "number" ? formatBytes(a.size) : t.file} className="w-full" />
      </a>
    </Tooltip>
  );
}

function LightboxImage({ url, name }: { url: string; name: string }) {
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
        <span className="block truncate text-xs font-medium text-ink" title={name}>{name}</span>
        <span className="mt-0.5 block truncate text-xs text-ink-3" title={hint ? `${detail} · ${hint}` : undefined}>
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
function QueueBar({ queue, streaming, action, onEdit, onDelete, onResume }: {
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
        <span className={cn("min-w-0 flex-1 truncate text-xs", paused ? "text-amber-700" : "text-ink-3")} title={status}>{status}</span>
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
                {count > 0 && <div className="mt-0.5 inline-flex items-center gap-1 text-xs text-ink-3"><Paperclip className="h-3 w-3" />{t.attachments(count)}</div>}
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

/** While a reply runs and the composer has content: unified split send control for 插话 / 排队 / 新话题发送. */
function StreamingSendControl({
  mode, effectiveAction, canSend, uploading, compact, onSubmit, onModeChange, onSendInNew,
}: {
  mode: SteerMode; effectiveAction: SteerMode; canSend: boolean; uploading: boolean; compact?: boolean;
  onSubmit: () => void; onModeChange: (next: SteerMode) => void; onSendInNew?: () => void;
}) {
  const t = useT().ask.composer, ts = useT().ask.steer;
  const [open, setOpen] = useState(false);
  const steering = effectiveAction === "steer";
  const Icon = steering ? CornerDownRight : ListEnd;
  const shortLabel = steering ? ts.steerShort : ts.queue;
  const altTip = t.altTip(MOD_KEY, mode === "steer" ? ts.queue : ts.steer);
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

interface ComposerBoxProps {
  variant: "welcome" | "thread"; value: string; onChange: (next: string) => void;
  /** `alt`: ⌘/Ctrl+Enter — while a reply runs it does the opposite of the steer mode. */
  onSubmit: (alt?: boolean) => void; onSendInNew?: () => void; onStop: () => void; streaming: boolean; compact?: boolean; placeholder: string;
  steerMode: SteerMode; onSteerModeChange: (next: SteerMode) => void;
  inputRef?: RefObject<HTMLTextAreaElement | null>; enginePicker?: ReactNode;
  attachments: ComposerAttachment[]; onAddFiles: (files: File[]) => void; onRemoveAttachment: (key: string) => void;
}

function ComposerBox({ variant, value, onChange, onSubmit, onSendInNew, onStop, streaming, compact, placeholder, steerMode, onSteerModeChange, inputRef, enginePicker, attachments, onAddFiles, onRemoveAttachment }: ComposerBoxProps) {
  const t = useT().ask.composer;
  const localRef = useRef<HTMLTextAreaElement>(null);
  const taRef = inputRef ?? localRef;
  const fileRef = useRef<HTMLInputElement>(null);
  const uploading = attachments.some((a) => !isReadyAttachment(a));
  const hasContent = Boolean(value.trim()) || attachments.length > 0;
  const canSend = !uploading && hasContent;
  const attachFull = attachments.length >= CHAT_ATTACHMENT_MAX_COUNT;
  const effectiveStreamingAction: SteerMode = attachments.length > 0 ? "queue" : steerMode;

  function onPaste(e: ClipboardEvent<HTMLTextAreaElement>) {
    const files = Array.from(e.clipboardData.files);
    if (!files.length) return;
    // Screenshots arrive as files only; when the clipboard also carries text, let the text paste through too.
    if (!e.clipboardData.types.includes("text/plain")) e.preventDefault();
    onAddFiles(files);
  }

  useEffect(() => {
    const el = taRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
  }, [value, taRef]);

  function onKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      if (canSend) onSubmit(e.metaKey || e.ctrlKey);
    }
  }

  const isWelcome = variant === "welcome";
  return (
    <div className={`bui-composer ${streaming ? "bui-composer-streaming" : ""}`}>
      <AttachmentStrip items={attachments} onRemove={onRemoveAttachment} />
      <textarea
        ref={taRef} rows={isWelcome ? 3 : 1} value={value} onChange={(e) => onChange(e.target.value)}
        onKeyDown={onKeyDown} onPaste={onPaste} placeholder={placeholder}
        className={`w-full resize-none bg-transparent text-sm leading-relaxed text-ink outline-none placeholder:text-ink-3 ${isWelcome ? "min-h-[76px] px-4 pt-3.5 pb-1" : "max-h-[160px] min-h-[38px] px-4 pt-3 pb-1"}`}
      />
      <div className="flex items-center justify-between gap-2 px-3 pb-2.5 pt-1">
        <div className="flex min-w-0 items-center gap-1">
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
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {streaming ? (
            <>
              <Tooltip content={t.stop}>
                <button type="button" onClick={onStop} aria-label={t.stop} className="flex size-8 shrink-0 items-center justify-center rounded-full bg-inset text-ink transition hover:bg-hover active:scale-[0.94]">
                  <Square className="h-3.5 w-3.5 fill-current" />
                </button>
              </Tooltip>
              {hasContent && (
                <StreamingSendControl
                  mode={steerMode} effectiveAction={effectiveStreamingAction} canSend={canSend} uploading={uploading} compact={compact}
                  onSubmit={() => onSubmit()} onModeChange={onSteerModeChange} onSendInNew={onSendInNew}
                />
              )}
            </>
          ) : (
            <Tooltip content={uploading ? t.uploading : t.send} shortcut={uploading ? undefined : "Enter"}>
              <button type="button" disabled={!canSend} onClick={() => onSubmit()} aria-label={t.send} className="flex size-8 shrink-0 items-center justify-center rounded-full bg-accent text-[var(--text-on-accent)] transition hover:opacity-90 active:scale-[0.94] disabled:cursor-default disabled:bg-hover-2 disabled:text-ink-3">
                <ArrowUp className="h-4 w-4" />
              </button>
            </Tooltip>
          )}
        </div>
      </div>
    </div>
  );
}

/**
 * Code-point offset (what the server counts) → UTF-16 index, snapped forward to a line start outside any code fence,
 * so a marker never splits a Markdown block.
 */
function steerCut(text: string, at: number): number {
  let i = 0;
  for (let n = 0; i < text.length && n < at; n++) i += (text.codePointAt(i) ?? 0) > 0xffff ? 2 : 1;
  if (i > 0 && i < text.length && text[i - 1] !== "\n") { const nl = text.indexOf("\n", i); i = nl === -1 ? text.length : nl + 1; }
  const fences = (s: string) => s.split("\n").filter((l) => l.trimStart().startsWith("```")).length;
  if (fences(text.slice(0, i)) % 2 === 1) {
    const close = text.slice(i).search(/^\s*```.*$/m);
    if (close === -1) return text.length;
    const nl = text.indexOf("\n", i + close);
    return nl === -1 ? text.length : nl + 1;
  }
  return i;
}

function SteerMarker({ steer }: { steer: AskSteer }) {
  const t = useT().ask.steer;
  const pending = steer.status === "pending";
  return (
    <div className="my-2.5 flex justify-end">
      <div className={cn("max-w-[85%] rounded-xl border bg-inset px-3 py-1.5", pending ? "border-dashed border-line-strong" : "border-line")}>
        <div className="mb-0.5 flex items-center gap-1 text-xs text-ink-3">
          {pending ? <LoaderCircle className="h-3 w-3 animate-spin" /> : <CornerDownRight className="h-3 w-3" />}
          {pending ? t.inserting : t.inserted}
        </div>
        <div className="whitespace-pre-wrap break-words text-sm leading-relaxed text-ink">{steer.text}</div>
      </div>
    </div>
  );
}

/** Reply text with the owner's inserted messages drawn where the engine took them; pending ones trail the text. */
function ReplyBody({ body, steers, running, onMsgId }: { body: string; steers?: AskSteer[]; running: boolean; onMsgId?: (id: string) => void }) {
  const parts = useMemo(() => {
    const delivered = (steers ?? []).filter((s) => s.status === "delivered").map((s) => ({ s, cut: steerCut(body, s.at ?? 0) })).sort((a, b) => a.cut - b.cut);
    const out: Array<{ text: string; marks: AskSteer[] }> = [];
    let pos = 0;
    for (const { s, cut } of delivered) {
      if (cut > pos || !out.length) out.push({ text: body.slice(pos, cut), marks: [] });
      out[out.length - 1].marks.push(s);
      pos = Math.max(pos, cut);
    }
    out.push({ text: body.slice(pos), marks: [] });
    return out;
  }, [body, steers]);
  const pending = (steers ?? []).filter((s) => s.status === "pending");
  return (
    <div className="min-w-0">
      {parts.map((p, i) => (
        <div key={i}>
          {p.text.trim() && <MarkdownBody markdown={p.text} onMessageId={onMsgId} className="text-sm leading-[1.7] text-ink" />}
          {p.marks.map((s) => <SteerMarker key={s.key} steer={s} />)}
        </div>
      ))}
      {running && body && <span aria-hidden className="bui-caret" />}
      {pending.map((s) => <SteerMarker key={s.key} steer={s} />)}
    </div>
  );
}

interface MessageCtx {
  onMsgId?: (id: string) => void;
  domLabel: (id?: string) => string | undefined;
  domainShort: (id: string) => string | undefined;
  runPrompt: (prompt: string) => void;
  decidePermission: (requestId: string, decision: ChatPermissionDecision) => Promise<void>;
  updateDraft: (next: Draft) => void;
  updateProposal: (next: ActionProposal) => void;
  updateTaskGroup: (next: TaskGroupView) => void;
  stopBackgroundRun: (messageId: string, runSessionId: string) => Promise<void>;
  openBrainSettings: () => void;
  onToast: ToastFn;
  onTodoChanged: () => void;
  toggleSelect: (id: string) => void;
  startShare: (id: string) => void;
  saveToObsidian: (id: string, body: string) => void;
  openImage: (messageId: string, index: number) => void;
  handoffToSession: (messageId: string, domain?: DomainId) => Promise<HandoffResult>;
  /** Session the rendered messages belong to (sub-agent status lookups). */
  sessionId: () => string | undefined;
  openSpawnCard: (target: SpawnCardTarget) => void;
  syncSubagents: (sessionId: string, followupStarted: boolean) => void;
  domainOptions: SelectOption<DomainId>[];
}

const renderProposals = (ctx: MessageCtx, compact: boolean, list: ActionProposal[], fallbackDom?: string, cls = "space-y-2 pt-1") =>
  list.length > 0 && (
    <div className={cls}>
      {list.map((p) => (
        <SessionApprovalCard key={p.id} proposal={p} domainLabel={ctx.domLabel(p.domain) || fallbackDom} compact={compact} onUpdated={ctx.updateProposal} onToast={ctx.onToast} onTodoChanged={ctx.onTodoChanged} />
      ))}
    </div>
  );

/** Handoff control in a running reply's header: move the reply to a task session (picking a domain if needed). */
function QuickHandoffControl({ m, ctx }: { m: AskMessage; ctx: MessageCtx }) {
  const tt = useT(), t = tt.ask.heavy;
  const [open, setOpen] = useState(false);
  const [domain, setDomain] = useState<DomainId>("");
  const [busy, setBusy] = useState(false);
  const needsPick = !m.runDomain || m.runDomain === "all";

  const submit = async (dom?: DomainId) => {
    setBusy(true);
    const res = await ctx.handoffToSession(m.id, dom);
    setBusy(false);
    if (res === "need_domain") setOpen(true);
    else if (res === "ok") setOpen(false);
  };

  if (!needsPick) {
    return (
      <Tooltip content={t.handoffNowTip}>
        <button
          type="button" disabled={busy} onClick={() => void submit()}
          className="inline-flex items-center gap-1 rounded-chip px-1.5 py-0.5 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink disabled:opacity-50"
        >
          {busy ? <LoaderCircle className="h-3 w-3 animate-spin" /> : <Wrench className="h-3 w-3" />}
          <span>{t.handoffNow}</span>
        </button>
      </Tooltip>
    );
  }
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <Tooltip content={t.handoffNowTip} disabled={open}>
        <PopoverTrigger asChild>
          <button
            type="button" disabled={busy}
            className={cn("inline-flex items-center gap-1 rounded-chip px-1.5 py-0.5 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink disabled:opacity-50", open && "bg-hover-2 text-ink")}
          >
            <Wrench className="h-3 w-3" />
            <span>{t.handoffNow}</span>
          </button>
        </PopoverTrigger>
      </Tooltip>
      <PopoverContent align="end" side="bottom" sideOffset={6} className="w-64 space-y-2.5 p-3">
        <div className="text-xs font-medium text-stone-700">{t.pickDomain}</div>
        <Select value={domain} onValueChange={setDomain} options={ctx.domainOptions} placeholder={t.selectDomain} aria-label={t.selectDomainAria} />
        <div className="flex items-center justify-end gap-1.5">
          <Button variant="ghost" size="xs" disabled={busy} onClick={() => setOpen(false)}>{tt.common.cancel}</Button>
          <Button variant="primary" size="xs" disabled={!domain} loading={busy} onClick={() => void submit(domain)}>{t.handoff}</Button>
        </div>
      </PopoverContent>
    </Popover>
  );
}

interface MessageItemProps {
  m: AskMessage; latest: boolean; replyText: string | undefined; streaming: boolean;
  isCompact: boolean; chatPermissionMode: ChatPermissionMode; ctx: MessageCtx;
  selecting: boolean; selected: boolean; staggerOrder: number;
}

// The wrapper keeps the same tree shape in and out of selection mode, so row state (drafts, panels) survives toggling.
function selectRowTone(selectable: boolean, selected: boolean): string {
  if (!selectable) return "opacity-45";
  if (selected) return "cursor-pointer bg-amber-50/80 ring-1 ring-amber-200/90";
  return "cursor-pointer hover:bg-stone-100/80";
}

const MessageItem = memo(function MessageItem({ selecting, selected, staggerOrder, ...props }: MessageItemProps) {
  const t = useT().ask.shareBar;
  const { m, ctx } = props;
  const selectable = selecting && isShareable(m);
  return (
    <div
      onClick={selectable ? () => ctx.toggleSelect(m.id) : undefined}
      className={selecting ? cn("-mx-2.5 flex items-start gap-3 rounded-2xl px-2.5 py-2 transition-colors", selectRowTone(selectable, selected)) : undefined}
    >
      {selecting && (
        <motion.div
          initial={{ opacity: 0, x: -8, scale: 0.85 }}
          animate={{ opacity: 1, x: 0, scale: 1 }}
          transition={{ delay: staggerOrder * 0.028, duration: 0.2, ease: EASE_OUT }}
          className="shrink-0 pt-1"
        >
          {selectable
            ? <Checkbox shape="circle" checked={selected} onCheckedChange={() => ctx.toggleSelect(m.id)} stopPropagation className="size-[22px] border-2 border-stone-400 bg-white shadow-sm" aria-label={selected ? t.unselectMsg : t.selectMsg} />
            : <span className="block size-[22px]" />}
        </motion.div>
      )}
      <div inert={selecting} className={selecting ? "pointer-events-none min-w-0 flex-1 select-none" : undefined}>
        <MessageBody {...props} />
      </div>
    </div>
  );
});

function MessageBody({ m, latest, replyText, streaming, isCompact, chatPermissionMode, ctx }: Omit<MessageItemProps, "selecting" | "selected" | "staggerOrder">) {
  const ta = useT().ask, t = ta.message;
  const isAsst = m.role === "assistant", running = m.status === "running";
  const parsed = useMemo(() => (isAsst ? extractChoice(m.content, running) : null), [isAsst, m.content, running]);
  const body = parsed?.body ?? m.content;
  const choice = parsed?.choice ?? null;
  const choiceState = useMemo<ChoiceState | null>(() => {
    if (!choice) return null;
    if (replyText === undefined) return { kind: "open" };
    const id = chosenOptionId(replyText, choice);
    return id ? { kind: "chosen", id } : { kind: "replied" };
  }, [choice, replyText]);
  const eventShort = m.eventDomain ? ctx.domainShort(m.eventDomain) : undefined;
  const clock = m.at ? formatClock(m.at) : "";
  if (m.role === "system_event" && m.eventKind === "session_proposal" && (m.proposals ?? []).length > 0) {
    return (
      <ZenoMessageRow compact={isCompact}>
        <div className="space-y-1">
          {renderProposals(ctx, isCompact, m.proposals ?? [], ctx.domLabel(m.eventDomain), "space-y-2")}
          <div className="pr-1 text-right text-2xs tabular-nums text-stone-400">{clock}</div>
        </div>
      </ZenoMessageRow>
    );
  }
  if (m.role === "system_event") {
    return (
      <ZenoMessageRow compact={isCompact}>
        <div className="space-y-2 rounded-xl border border-stone-200/85 bg-[#faf9f6] px-3.5 py-2.5">
          <div className="flex items-center gap-2 text-xs text-stone-500">
            <Badge tone="neutral">{eventKindLabel(m.eventKind)}</Badge>
            {eventShort !== undefined && <span className="font-medium text-stone-600">{eventShort}</span>}
            <span className="ml-auto tabular-nums">{clock}</span>
          </div>
          <div className="text-sm leading-relaxed text-stone-700"><MarkdownBody markdown={m.content} onMessageId={ctx.onMsgId} /></div>
          {renderProposals(ctx, isCompact, m.proposals ?? [])}
        </div>
      </ZenoMessageRow>
    );
  }
  if (m.role === "subagent_report") {
    return (
      <ZenoMessageRow compact={isCompact}>
        <SubagentReport spawns={m.spawns ?? []} digest={m.content} clock={clock} hint={m.origin === "subagents" ? t.fromSubagents : null} onOpenCard={ctx.openSpawnCard} />
      </ZenoMessageRow>
    );
  }
  if (m.role === "user") {
    const thumb = isCompact ? "size-16" : "size-24";
    // Turns this tab picked up by re-attaching say where they came from (persisted Feishu turns keep their channel).
    const originHint = m.channel === "feishu_bot" || m.origin === "feishu_bot" ? t.fromFeishu : m.origin === "queue" ? t.fromQueue : m.origin === "subagents" ? t.fromSubagents : null;
    const images = imageAttachments(m.attachments), files = (m.attachments ?? []).filter((a) => a.kind === "file");
    return (
      <div className="group flex flex-col items-end gap-1">
        {images.length > 0 && (
          <div className="flex max-w-[82%] flex-wrap justify-end gap-2">
            {images.map((a, i) => (
              <BubbleThumb key={a.id ?? `${a.url}-${i}`} url={a.url} name={a.name} className={thumb} onOpen={() => ctx.openImage(m.id, i)} />
            ))}
          </div>
        )}
        {files.length > 0 && (
          <div className="flex max-w-[82%] flex-wrap justify-end gap-2">
            {files.map((a, i) => <BubbleFile key={a.id ?? `${a.url}-${i}`} a={a} />)}
          </div>
        )}
        {m.content && (
          <div className="flex items-end justify-end gap-2">
            <CopyIconButton text={m.content} label={ta.copyQuestion} className="opacity-0 group-hover:opacity-100 focus:opacity-100" />
            <div className="bui-user-bubble">{m.content}</div>
          </div>
        )}
        {originHint && <span className="pr-1 text-xs text-ink-3">{originHint} · {clock}</span>}
      </div>
    );
  }
  return (
    <ZenoMessageRow compact={isCompact} running={running} as="article" animate>
      {/* The avatar already identifies Zeno; only a running status line sits beside it. Otherwise nudge the body
          down so its first line centers on the avatar. */}
      <div className={cn("space-y-2.5", !running && (isCompact ? "pt-0.5" : "pt-1"))}>
        {running && (
          <div className={`flex items-center justify-between gap-2 ${isCompact ? "h-6" : "h-7"}`}>
            <span className="text-2xs font-medium text-accent-ink">{t.responding}</span>
            {!m.handedOff && <QuickHandoffControl m={m} ctx={ctx} />}
          </div>
        )}
        <AgentProcessPanel toolCalls={m.toolCalls ?? []} running={running} hasText={Boolean(m.content)} hasError={m.status === "error"} durationSeconds={m.durationSeconds} />
        {!!m.spawns?.length && (
          <SubagentGroup spawns={m.spawns} runId={m.runId} sessionId={ctx.sessionId()} onOpenCard={ctx.openSpawnCard} onToast={ctx.onToast} onSync={ctx.syncSubagents} />
        )}
        {!!m.permissions?.length && (
          <div className="space-y-2">{m.permissions.map((p) => <PermissionCard key={p.request_id} permission={p} onDecide={(id, d) => void ctx.decidePermission(id, d)} />)}</div>
        )}
        {m.steers?.length ? <ReplyBody body={body} steers={m.steers} running={running} onMsgId={ctx.onMsgId} /> : body && (
          <div className="min-w-0">
            <MarkdownBody markdown={body} onMessageId={ctx.onMsgId} className="text-sm leading-[1.7] text-ink" />
            {running && <span aria-hidden className="bui-caret" />}
          </div>
        )}
        {choice && choiceState && (
          <ChoiceCard choice={choice} state={choiceState} clickable={latest && !streaming} compact={isCompact} onPick={(o) => { if (!streaming) ctx.runPrompt(choiceReply(o)); }} />
        )}
        {renderProposals(ctx, isCompact, m.proposals ?? [], undefined, "space-y-2.5 pt-1")}
        {!!m.taskGroups?.length && (
          <div className="space-y-2.5 pt-1">
            {m.taskGroups.map((v) => (
              <TaskGroupCard key={v.group.id} view={v} domainLabel={ctx.domLabel(v.group.domain)} compact={isCompact} onUpdated={ctx.updateTaskGroup} onToast={ctx.onToast} onTodoChanged={ctx.onTodoChanged} />
            ))}
          </div>
        )}
        {!!m.drafts?.length && (
          <div className="space-y-2 pt-1">{m.drafts.map((d) => <DraftCard key={d.id} draft={d} onUpdated={ctx.updateDraft} onToast={ctx.onToast} />)}</div>
        )}
        {m.status === "error" && m.errorText && (
          <div role="alert" className="flex items-start gap-2 rounded-card border border-rose-200 bg-red-tint px-3.5 py-2.5 text-xs leading-relaxed text-red">
            <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <div className="min-w-0 flex-1">
              <span>{m.errorText}</span>
              {m.busySessionId && <button type="button" onClick={() => void ctx.stopBackgroundRun(m.id, m.busySessionId!)} className="ml-2 font-medium underline transition hover:opacity-80">{t.stop}</button>}
              {!m.busySessionId && /聊天权限|权限拒绝|chat permission|permission denied/i.test(m.errorText) && chatPermissionMode !== "full_access" && ( // i18n-ignore: matches backend error text
                <button type="button" onClick={ctx.openBrainSettings} className="ml-2 font-medium underline transition hover:opacity-80">{t.goPermission}</button>
              )}
            </div>
          </div>
        )}
        {!running && (m.content || m.errorText || m.engine) && (
          <footer className="flex flex-wrap items-center gap-2.5 pt-0.5 text-xs text-ink-3">
            {body && <CopyIconButton text={body} label={ta.copyAnswer} />}
            {body && <SaveNoteIconButton onClick={() => ctx.saveToObsidian(m.id, body)} />}
            <ShareIconButton onClick={() => ctx.startShare(m.id)} />
            <span className="ml-auto flex min-w-0 items-center gap-2">
              <RunCost m={m} />
              {clock && <Tooltip content={formatRunMeta(m)} side="left"><time className="cursor-default tabular-nums">{clock}</time></Tooltip>}
            </span>
          </footer>
        )}
      </div>
    </ZenoMessageRow>
  );
}

export function AskZenoWorkspace({
  controller, mode, onClose, onExpandToPage, domainScope = "all", onOpenMessage, onToast, onTodoChanged,
}: AskZenoWorkspaceProps) {
  const domains = useDomains();
  const tt = useT(), t = tt.ask;
  const {
    sessions, maxConcurrent, unreadIds, isNewDraft, canUnbindTodo,
    selectSession, createNewSession, sendInNewSession, deleteSession,
    activeDomain, sessionId, todoId, todoTitle, rollingSummary, archivedCount, messages: sessionMessages,
    updateDraft, ensureDefaultSession, input, setInput, streaming, sendMessage,
    attachments, addFiles, removeAttachment, takeAttachments, queue, queueSupported, queueAction, queueMessage, removeQueued, editQueued, resumeQueue,
    steerMessage, steerMode, setSteerMode, handoffToSession, syncSubagents,
    stopStreaming, stopBackgroundRun, clearBoundTodo, updateProposal, updateTaskGroup, decidePermission,
    engines, enginePref, chooseEnginePref, refreshEngines,
    chatPermissionMode, savingPermissionMode, setChatPermissionMode,
  } = controller;

  const [railOpen, setRailOpen] = useState<boolean>(() => readJsonStorage<boolean>("zeno.ask.railOpen", true));
  const toggleRail = useCallback(() => {
    setRailOpen((prev) => {
      const next = !prev;
      writeJsonStorage("zeno.ask.railOpen", next);
      return next;
    });
  }, []);

  const messages = useMemo(
    () => sessionMessages.filter((m) => !(m.role === "system_event" && (m.eventKind === "reminder" || m.eventKind === "triage"))),
    [sessionMessages],
  );

  // Primitive per-row choice inputs (last assistant id, first user reply after each assistant turn) keep memoized rows stable.
  const choiceMeta = useMemo(() => {
    const replies = new Map<string, string>();
    let lastAsst: string | undefined, pending: string[] = [];
    for (const m of messages) {
      if (m.role === "assistant") { lastAsst = m.id; pending.push(m.id); }
      else if (m.role === "user") { for (const id of pending) replies.set(id, m.content); pending = []; }
      // A follow-up report is that turn's user side: earlier choices stay unanswered but are no longer pending.
      else if (m.role === "subagent_report") pending = [];
    }
    return { lastAsst, replies };
  }, [messages]);

  const { confirm, dialog: confirmDialog } = useConfirm();
  const ensureDefaultRef = useRef(ensureDefaultSession);
  ensureDefaultRef.current = ensureDefaultSession;
  useEffect(() => { ensureDefaultRef.current(); }, []);

  const [showScrollBottom, setShowScrollBottom] = useState(false);
  const [summaryOpen, setSummaryOpen] = useState(false);
  // Share-as-image selection mode: null = off; otherwise the picked message ids.
  const [selection, setSelection] = useState<Set<string> | null>(null);
  const [exporting, setExporting] = useState<"copy" | "download" | null>(null);
  const selecting = selection !== null;
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const nearBottomRef = useRef(true);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  // Lightbox points at a message + index among that message's images (files never open here) and reads it live.
  const [lightboxTarget, setLightboxTarget] = useState<{ messageId: string; index: number } | null>(null);
  const lightbox = lightboxTarget ? imageAttachments(sessionMessages.find((m) => m.id === lightboxTarget.messageId)?.attachments)[lightboxTarget.index] ?? null : null;
  const lastLightboxRef = useRef(lightbox);
  if (lightbox) lastLightboxRef.current = lightbox;
  const activeLightbox = lastLightboxRef.current;
  const [dragging, setDragging] = useState(false);
  const dragDepthRef = useRef(0);

  const isCompact = mode === "drawer";
  const domainMeta = activeDomain === "all" ? undefined : domains.byId[activeDomain];
  const scopeForLinks = activeDomain !== "all" ? activeDomain : domainScope;
  const suggestions = useMemo(() => buildSuggestions(t.suggestions, activeDomain, todoId, todoTitle), [t, activeDomain, todoId, todoTitle]);

  const scrollToBottom = useCallback((behavior: ScrollBehavior = "smooth") => {
    const el = scrollRef.current;
    if (el) el.scrollTo({ top: el.scrollHeight, behavior });
  }, []);

  const hasMessages = messages.length > 0;
  // Entering the view / switching sessions: jump to the bottom before paint instead of smooth-scrolling from the top.
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    nearBottomRef.current = true;
    el.scrollTop = el.scrollHeight;
  }, [sessionId, hasMessages]);

  // Keep the thread pinned while content settles / streams, unless the user has scrolled up.
  useEffect(() => {
    const el = scrollRef.current, content = contentRef.current;
    if (!el || !content || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => { if (nearBottomRef.current) el.scrollTop = el.scrollHeight; });
    ro.observe(content);
    ro.observe(el);
    return () => ro.disconnect();
  }, [hasMessages]);

  function handleScroll() {
    const el = scrollRef.current;
    if (!el) return;
    const near = el.scrollHeight - el.scrollTop - el.clientHeight < 72;
    nearBottomRef.current = near;
    setShowScrollBottom(!near && el.scrollHeight > el.clientHeight + 80);
  }

  const runPrompt = (prompt: string) => { nearBottomRef.current = true; void sendMessage(prompt); };
  const submitCurrentInput = (alt = false) => {
    const msg = input.trim();
    if (attachments.some((a) => !isReadyAttachment(a)) || (!msg && !attachments.length)) return;
    const cap = attachmentCapError(attachments);
    if (cap) { onToast(cap); return; }
    // While a reply runs, Enter inserts the text into it (steer) or queues it, per the steer mode; ⌘/Ctrl+Enter does
    // the other. Steers are text-only, so a message with attachments always queues.
    if (streaming && (steerMode === "steer") !== alt) {
      if (!attachments.length) {
        setInput("");
        nearBottomRef.current = true;
        void steerMessage(msg);
        return;
      }
      onToast(t.composer.steerTextOnly);
    }
    // While a reply runs the message joins the server queue (sent in order after it); a refusal puts it back in the composer.
    if (streaming) {
      if (!queueSupported) { onToast(t.ctl.queueUnsupported); return; }
      const items = takeAttachments();
      setInput("");
      void queueMessage(msg, items);
      return;
    }
    const items = takeAttachments();
    setInput("");
    nearBottomRef.current = true;
    void sendMessage(msg, { attachments: items, restoreText: true });
  };
  const submitInNewChat = () => {
    const msg = input.trim();
    if (attachments.some((a) => !isReadyAttachment(a)) || (!msg && !attachments.length)) return;
    const cap = attachmentCapError(attachments);
    if (cap) { onToast(cap); return; }
    const items = takeAttachments();
    setInput("");
    nearBottomRef.current = true;
    void sendInNewSession(msg, items);
  };
  const handleNewSession = useCallback(() => {
    if (isNewDraft && messages.length === 0 && !input && !attachments.length) {
      composerRef.current?.focus();
      return;
    }
    createNewSession();
    requestAnimationFrame(() => composerRef.current?.focus());
  }, [attachments.length, createNewSession, input, isNewDraft, messages.length]);
  const handleDeleteSession = useCallback(async (s: ChatSessionSummary) => {
    const ok = await confirm({
      title: t.sessions.deleteConfirmTitle,
      description: t.sessions.deleteConfirmDesc(Boolean(s.running)),
      confirmText: tt.common.delete, cancelText: tt.common.cancel, tone: "danger",
    });
    if (!ok) return;
    void deleteSession(s.id);
  }, [confirm, deleteSession, t.sessions, tt.common.cancel, tt.common.delete]);
  const resumeQueued = () => { nearBottomRef.current = true; void resumeQueue(); };
  const hasFiles = (e: DragEvent) => Array.from(e.dataTransfer.types).includes("Files");
  const dropHandlers = selecting ? {} : {
    onDragEnter: (e: DragEvent<HTMLDivElement>) => { if (!hasFiles(e)) return; e.preventDefault(); dragDepthRef.current += 1; setDragging(true); },
    onDragOver: (e: DragEvent<HTMLDivElement>) => { if (!hasFiles(e)) return; e.preventDefault(); e.dataTransfer.dropEffect = "copy"; },
    onDragLeave: (e: DragEvent<HTMLDivElement>) => { if (!hasFiles(e)) return; dragDepthRef.current = Math.max(0, dragDepthRef.current - 1); if (!dragDepthRef.current) setDragging(false); },
    onDrop: (e: DragEvent<HTMLDivElement>) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      dragDepthRef.current = 0; setDragging(false);
      addFiles(Array.from(e.dataTransfer.files));
    },
  };

  const toggleSelect = useCallback((id: string) => {
    setSelection((prev) => {
      if (!prev) return prev;
      const next = new Set(prev);
      if (next.has(id)) next.delete(id); else next.add(id);
      return next;
    });
  }, []);
  const startShare = (id: string) => {
    // The share bar replaces the composer (and its Stop button), so don't enter selection mid-stream.
    if (streaming) { onToast(t.shareBar.busy); return; }
    const idx = messages.findIndex((m) => m.id === id);
    if (idx === -1) return;
    const next = new Set([id]);
    // The turn's user side: the owner's message, or the batch report of a sub-agent follow-up.
    for (let i = idx - 1; i >= 0; i--) if (messages[i].role === "user" || messages[i].role === "subagent_report") { next.add(messages[i].id); break; }
    setSelection(next);
  };
  const cancelSelection = useCallback(() => setSelection(null), []);

  const shareableIds = useMemo(() => messages.filter(isShareable).map((m) => m.id), [messages]);
  const selectedMessages = useMemo(() => (selection ? messages.filter((m) => selection.has(m.id) && isShareable(m)) : []), [messages, selection]);
  const allSelected = shareableIds.length > 0 && selectedMessages.length === shareableIds.length;
  const toggleSelectAll = () => setSelection(allSelected ? new Set() : new Set(shareableIds));

  // Leaving the session (or emptying it) drops any half-finished selection.
  useEffect(() => { setSelection(null); }, [sessionId]);

  // Esc cancels selection. Capture on window so it runs before the drawer's Radix Esc handler, which then sees defaultPrevented.
  useEffect(() => {
    if (!selecting) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      e.stopPropagation();
      if (!exporting) setSelection(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [selecting, exporting]);

  const openBrainSettings = useCallback(() => { if (mode === "drawer") onClose?.(); settingsSectionRequest.emit("brain"); }, [mode, onClose]);

  const handleSelectChatPermissionMode = useCallback(async (nextMode: ChatPermissionMode) => {
    if (nextMode === chatPermissionMode) return;
    if (nextMode === "full_access") {
      const ok = await confirm({
        title: t.fullAccessConfirm.title,
        description: t.fullAccessConfirm.description,
        confirmText: t.fullAccessConfirm.confirm, cancelText: tt.common.cancel, tone: "danger",
      });
      if (!ok) return;
    }
    void setChatPermissionMode(nextMode);
  }, [chatPermissionMode, confirm, setChatPermissionMode, t, tt]);

  const [saveNoteSource, setSaveNoteSource] = useState<SaveToObsidianSource | null>(null);
  const saveToObsidian = (id: string, body: string) => {
    const firstHeading = body.match(/^#{1,3}\s+(.+)$/m)?.[1]?.trim();
    const idx = messages.findIndex((m) => m.id === id);
    let userPrompt = "";
    for (let i = idx - 1; i >= 0; i--) {
      if (messages[i].role === "user" && messages[i].content.trim()) {
        userPrompt = messages[i].content.trim().split("\n")[0];
        break;
      }
    }
    const fallbackLine = body.trim().split("\n").find((l) => l.trim())?.replace(/^[#>*\-\s]+/, "").trim() ?? "";
    const rawTitle = firstHeading || todoTitle || userPrompt || fallbackLine || "Zeno";
    setSaveNoteSource({
      domain: activeDomain !== "all" ? activeDomain : undefined,
      title: rawTitle.slice(0, 72),
      content: body,
      sourceKind: "ask_zeno",
      todoId: todoId ?? undefined,
    });
  };

  // Latest-ref pattern: row callbacks keep a stable identity across keystrokes / streamed tokens.
  const latestRef = useRef({ onOpenMessage, scopeForLinks, runPrompt, decidePermission, updateDraft, updateProposal, updateTaskGroup, stopBackgroundRun, openBrainSettings, onToast, onTodoChanged, startShare, saveToObsidian, handoffToSession, syncSubagents, sessionId });
  latestRef.current = { onOpenMessage, scopeForLinks, runPrompt, decidePermission, updateDraft, updateProposal, updateTaskGroup, stopBackgroundRun, openBrainSettings, onToast, onTodoChanged, startShare, saveToObsidian, handoffToSession, syncSubagents, sessionId };
  const openImage = useCallback((messageId: string, index: number) => setLightboxTarget({ messageId, index }), []);
  const [spawnCard, setSpawnCard] = useState<SpawnCardTarget | null>(null);
  // A sub-agent card belongs to the session it was opened from.
  useEffect(() => { setSpawnCard(null); }, [sessionId]);
  const canOpenMsg = scopeForLinks !== "all";
  const ctx = useMemo<MessageCtx>(() => {
    const L = () => latestRef.current;
    return {
      onMsgId: canOpenMsg ? (id) => { const { scopeForLinks: sc, onOpenMessage: open } = L(); if (sc !== "all") open(sc, id); } : undefined,
      domLabel: (id) => (id ? domains.byId[id]?.short_label || domains.byId[id]?.label : undefined),
      domainShort: (id) => domains.byId[id]?.short_label,
      runPrompt: (prompt) => L().runPrompt(prompt),
      decidePermission: (requestId, decision) => L().decidePermission(requestId, decision),
      updateDraft: (next) => L().updateDraft(next),
      updateProposal: (next) => L().updateProposal(next),
      updateTaskGroup: (next) => L().updateTaskGroup(next),
      stopBackgroundRun: (messageId, runSessionId) => L().stopBackgroundRun(messageId, runSessionId),
      openBrainSettings: () => L().openBrainSettings(),
      onToast: (...args) => L().onToast(...args),
      onTodoChanged: () => L().onTodoChanged?.(),
      toggleSelect,
      startShare: (id) => L().startShare(id),
      saveToObsidian: (id, body) => L().saveToObsidian(id, body),
      openImage,
      handoffToSession: (messageId, domain) => L().handoffToSession(messageId, domain),
      sessionId: () => L().sessionId ?? MAIN_SESSION_ID,
      openSpawnCard: (target) => setSpawnCard(target),
      syncSubagents: (sid, followupStarted) => L().syncSubagents(sid, followupStarted),
      domainOptions: domains.list.map((d) => ({ value: d.id, label: d.label, dotColor: d.color })),
    };
  }, [canOpenMsg, domains, toggleSelect, openImage]);
  const summaryBody = useMemo(() => rollingSummary ? <MarkdownBody markdown={rollingSummary} onMessageId={ctx.onMsgId} /> : null, [rollingSummary, ctx]);

  const runExport = (kind: "copy" | "download") => {
    if (exporting || !selectedMessages.length) return;
    setExporting(kind);
    // Kick off rendering synchronously so the clipboard write below still runs inside the click's user activation.
    const blob = renderShareImage(selectedMessages, ctx.domainShort, choiceMeta.replies);
    const done = kind === "copy" ? copyImage(blob) : blob.then((b) => { downloadImage(b); return "downloaded" as const; });
    void done
      .then((result) => {
        if (kind === "download") onToast(t.shareBar.downloaded);
        else if (result === "copied") onToast(t.shareBar.copiedImage);
        else onToast(t.shareBar.clipboardFallback);
        setSelection(null);
      })
      .catch((err) => onToast(err instanceof ShareTooLongError ? err.message : errMsg(err, t.shareBar.failed)))
      .finally(() => setExporting(null));
  };

  const composerShared = {
    value: input, onChange: setInput, onSubmit: submitCurrentInput, onSendInNew: submitInNewChat, onStop: stopStreaming,
    streaming, compact: isCompact, placeholder: t.composer.placeholder, inputRef: composerRef, steerMode, onSteerModeChange: setSteerMode,
    attachments, onAddFiles: addFiles, onRemoveAttachment: removeAttachment,
    enginePicker: (
      <EnginePicker
        engines={engines} value={enginePref} onChange={chooseEnginePref} onOpen={() => void refreshEngines()} disabled={streaming} align="start"
        chatPermissionMode={chatPermissionMode} savingPermissionMode={savingPermissionMode}
        onSelectPermissionMode={(next) => void handleSelectChatPermissionMode(next)} onOpenBrainSettings={openBrainSettings}
      />
    ),
  };

  const sessionListProps = {
    sessions, activeId: sessionId ?? MAIN_SESSION_ID, isNewDraft, streaming, maxConcurrent, unreadIds,
    onSelect: selectSession, onNew: handleNewSession, onDelete: (s: ChatSessionSummary) => void handleDeleteSession(s),
  };

  const queuedBar = (
    <AnimatePresence initial={false}>
      {queue && queue.items.length > 0 && (
        <QueueBar
          key="queue" queue={queue} streaming={streaming} action={queueAction}
          onEdit={(id) => void editQueued(id)} onDelete={(id) => void removeQueued(id)} onResume={resumeQueued}
        />
      )}
    </AnimatePresence>
  );

  const domainChip = domainMeta ? (
    <Tooltip side="bottom" content={t.header.domainTip(domainMeta.label)}>
      <span className={`inline-flex cursor-default items-center gap-1.5 rounded-chip px-2 py-0.5 text-xs font-medium leading-4 ${DOM_CLS.chip}`} style={domStyle(domainMeta.color)}>
        <span className={`size-1.5 rounded-full ${DOM_CLS.dot}`} />{domainMeta.label} · {t.header.focus}
      </span>
    </Tooltip>
  ) : (
    <Tooltip side="bottom" content={t.header.allTip}>
      <Badge tone="neutral" className="cursor-default">{tt.common.all}</Badge>
    </Tooltip>
  );

  const threadMaxW = isCompact ? "max-w-full" : "max-w-[clamp(760px,80cqi,1200px)]";
  const welcomeMaxW = isCompact ? "max-w-full" : "max-w-[clamp(660px,68cqi,920px)]";

  return (
    <div className="beautiful-ui flex h-full min-h-0 flex-1 overflow-hidden bg-surface text-ink">
      {!isCompact && <SessionSidebar open={railOpen} onToggle={toggleRail} {...sessionListProps} />}
      <div className="@container relative flex min-w-0 flex-1 flex-col overflow-hidden bg-surface" {...dropHandlers}>
        <AnimatePresence>
          {dragging && (
            <motion.div
              aria-hidden
              initial={{ opacity: 0, scale: 0.985 }}
              animate={{ opacity: 1, scale: 1 }}
              exit={{ opacity: 0, scale: 0.985 }}
              transition={FAST_EASE}
              className="pointer-events-none absolute inset-3 z-30 flex items-center justify-center rounded-2xl border-2 border-dashed border-amber-400/80 bg-amber-50/88 backdrop-blur-xs"
            >
              <span className="inline-flex items-center gap-2 text-sm font-medium text-accent-ink">
                <Paperclip className="zeno-float h-4 w-4" />{t.composer.dropHint(CHAT_ATTACHMENT_MAX_COUNT, CHAT_IMAGE_MAX_COUNT)}
              </span>
            </motion.div>
          )}
        </AnimatePresence>
        {isCompact ? (
          <header className="flex shrink-0 items-center justify-between gap-2 border-b border-line bg-[#fdfcfa]/90 px-4 py-2 backdrop-blur-xs">
            <div className="flex min-w-0 items-center gap-2">
              <InteractiveZenoButton size={26} busy={streaming} label="Zeno" className="group flex shrink-0 items-center justify-center rounded-lg p-0.5 transition active:scale-[0.95]" />
              <SessionSwitcher {...sessionListProps} />
              {domainChip}
            </div>
            <div className="flex shrink-0 items-center gap-1">
              {onExpandToPage && <Tooltip content={t.header.expandTip} side="bottom"><Button variant="ghost" size="xs" onClick={onExpandToPage}><Maximize2 className="h-3.5 w-3.5" />{t.header.expand}</Button></Tooltip>}
              {onClose && <Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={tt.common.close}><X className="h-4 w-4" /></Button>}
            </div>
          </header>
        ) : (
          <div className={cn("shrink-0 items-center justify-between gap-2 border-b border-line bg-[#fdfcfa]/90 px-4 py-2 backdrop-blur-xs", railOpen ? "flex md:hidden" : "flex")}>
            <SessionSwitcher {...sessionListProps} showExpandRail={!railOpen} onExpandRail={toggleRail} />
            <div className="flex shrink-0 items-center gap-2">
              {domainChip}
              {streaming && (
                <span className="inline-flex items-center gap-1.5 rounded-chip border border-amber-200/80 bg-accent-tint px-2 py-0.5 text-xs font-medium leading-4 text-accent-ink">
                  <span className="size-1.5 animate-pulse rounded-full bg-amber-500" />{t.header.thinking}
                </span>
              )}
            </div>
          </div>
        )}

        {todoId && (
          <div className="shrink-0 space-y-1.5 border-b border-line bg-page px-4 py-2 sm:px-6">
            <div className={`mx-auto flex ${threadMaxW} items-center justify-between gap-2 rounded-control border border-amber-200/80 bg-accent-tint px-2.5 py-1 text-xs text-accent-ink`}>
              <span className="truncate"><span className="opacity-70">{t.header.focusLabel}</span>{todoTitle || todoId}</span>
              {canUnbindTodo && <Tooltip content={t.header.unbind}><button type="button" onClick={clearBoundTodo} aria-label={t.header.unbind} className="shrink-0 rounded p-0.5 opacity-70 transition hover:bg-amber-200/50 hover:opacity-100"><X className="h-3 w-3" /></button></Tooltip>}
            </div>
          </div>
        )}

        {messages.length === 0 ? (
          <div className="flex min-h-0 flex-1 flex-col items-center justify-center overflow-y-auto px-5 py-8">
            <motion.div
              initial={{ opacity: 0, y: 6 }}
              animate={{ opacity: 1, y: 0 }}
              transition={FAST_EASE}
              className={`w-full space-y-6 ${welcomeMaxW}`}
            >
              <div className="flex flex-col items-center space-y-3 text-center">
                <InteractiveZenoButton size={isCompact ? 48 : 60} busy={streaming} label={t.welcome.greet} glow logoClassName="relative" className="relative flex items-center justify-center rounded-3xl p-2 transition active:scale-[0.96]" />
                <div className="space-y-1.5">
                  <h1 className={`font-semibold tracking-tight text-ink ${isCompact ? "text-base" : "text-xl"}`}>{todoId ? t.welcome.todoTitle : t.welcome.title}</h1>
                  <p className="text-sm text-ink-3">
                    {activeDomain === "all" ? t.welcome.allSub : t.welcome.domainSub(domainMeta?.label ?? activeDomain)}
                  </p>
                </div>
              </div>
              <div>
                {queuedBar}
                <ComposerBox variant="welcome" {...composerShared} />
              </div>
              <div className="space-y-2">
                <div className="px-0.5 text-xs font-medium text-ink-3">{t.welcome.start}</div>
                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                  {suggestions.map(({ Icon, title, description, prompt }) => (
                    <button
                      key={title}
                      type="button"
                      onClick={() => runPrompt(prompt)}
                      className="bui-suggestion-card group"
                    >
                      <span className="flex items-center gap-2">
                        <Icon className="h-4 w-4 text-ink-2 transition-colors group-hover:text-accent-ink" />
                        <span className="text-sm font-semibold text-ink">{title}</span>
                        <ArrowUpRight className="ml-auto h-3.5 w-3.5 -translate-x-0.5 translate-y-0.5 text-ink-3 opacity-0 transition group-hover:translate-x-0 group-hover:translate-y-0 group-hover:text-accent-ink group-hover:opacity-100" />
                      </span>
                      <span className="line-clamp-2 text-xs leading-relaxed text-ink-2">{description}</span>
                    </button>
                  ))}
                </div>
              </div>
            </motion.div>
          </div>
        ) : (
          <>
            <div ref={scrollRef} onScroll={handleScroll} className="min-h-0 flex-1 overflow-y-auto px-4 pt-6 pb-10 sm:px-6">
              <div ref={contentRef} className={`mx-auto space-y-6 ${threadMaxW}`}>
                {rollingSummary && (
                  <div className="rounded-xl border border-stone-200/90 bg-stone-50/70 px-3.5 py-2.5">
                    <button type="button" onClick={() => setSummaryOpen((v) => !v)} className="flex w-full items-center justify-between gap-2 text-left text-xs font-medium text-stone-700">
                      <span className="inline-flex items-center gap-1.5"><History className="h-3.5 w-3.5 text-stone-500" />{t.summary.archived(archivedCount)}</span>
                      <span className="inline-flex items-center gap-1 text-xs text-stone-500">
                        <span>{summaryOpen ? t.summary.collapse : t.summary.expand}</span>
                        <ChevronRight className={`h-3.5 w-3.5 transition-transform duration-200 ${summaryOpen ? "rotate-90" : ""}`} />
                      </span>
                    </button>
                    <Collapsible open={summaryOpen} mountOnFirstOpen>
                      <div className="mt-2 border-t border-stone-200/80 pt-2 text-xs leading-relaxed text-stone-600">{summaryBody}</div>
                    </Collapsible>
                  </div>
                )}

                {messages.map((m, idx) => (
                  <MessageItem
                    key={m.id} m={m} latest={m.id === choiceMeta.lastAsst} replyText={choiceMeta.replies.get(m.id)}
                    streaming={streaming} isCompact={isCompact} chatPermissionMode={chatPermissionMode} ctx={ctx}
                    selecting={selecting} selected={selection?.has(m.id) ?? false}
                    staggerOrder={Math.min(8, Math.max(0, messages.length - 1 - idx))}
                  />
                ))}

              </div>
            </div>

            <div className="relative shrink-0 bg-gradient-to-t from-surface via-surface to-surface/0 px-4 pt-2 pb-4 sm:px-6">
              <AnimatePresence>
                {showScrollBottom && !selecting && (
                  <motion.div
                    initial={{ opacity: 0, y: 10, scale: 0.85 }}
                    animate={{ opacity: 1, y: 0, scale: 1 }}
                    exit={{ opacity: 0, y: 8, scale: 0.85 }}
                    transition={SPRING_POP}
                    className="absolute -top-11 left-1/2 -translate-x-1/2"
                  >
                    <Tooltip content={t.scrollBottom}><button
                      type="button" onClick={() => { nearBottomRef.current = true; scrollToBottom("smooth"); }}
                      aria-label={t.scrollBottom}
                      className="flex size-8 items-center justify-center rounded-full border border-stone-200/90 bg-surface/95 text-ink-2 shadow-md backdrop-blur-xs transition hover:border-amber-400/75 hover:text-ink active:scale-95"
                    >
                      <ArrowDown className="h-4 w-4" />
                    </button></Tooltip>
                  </motion.div>
                )}
              </AnimatePresence>
              <div className={`mx-auto ${threadMaxW}`}>
                {selecting ? (
                  <motion.div initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} transition={FAST_EASE}>
                    <ShareBar
                      count={selectedMessages.length} allSelected={allSelected} canSelectAll={shareableIds.length > 0} exporting={exporting}
                      onToggleAll={toggleSelectAll} onCancel={cancelSelection} onDownload={() => runExport("download")} onCopy={() => runExport("copy")}
                    />
                  </motion.div>
                ) : (
                  <div>
                    {queuedBar}
                    <ComposerBox variant="thread" {...composerShared} />
                  </div>
                )}
              </div>
            </div>
          </>
        )}
      </div>
      {confirmDialog}
      <SaveToObsidianDialog open={saveNoteSource !== null} source={saveNoteSource} onClose={() => setSaveNoteSource(null)} onToast={onToast} />
      <SpawnCardDrawer target={spawnCard} onClose={() => setSpawnCard(null)} onToast={onToast} onTodoChanged={onTodoChanged} />
      <Dialog open={lightbox !== null} onOpenChange={(open) => { if (!open) setLightboxTarget(null); }}>
        {activeLightbox && (
          <DialogContent aria-label={activeLightbox.name} className="flex max-h-[92vh] w-auto max-w-[min(92vw,1200px)] flex-col bg-white p-0">
            <div className="flex items-center gap-2 border-b border-stone-200/80 px-4 py-2.5">
              <DialogTitle className="min-w-0 flex-1 truncate text-base font-semibold text-stone-900" title={activeLightbox.name}>{activeLightbox.name}</DialogTitle>
              <Tooltip content={t.image.openOriginal}>
                <a href={activeLightbox.url} target="_blank" rel="noreferrer" aria-label={t.image.openOriginal} className="inline-flex size-7 items-center justify-center rounded-md text-stone-500 transition hover:bg-stone-100 hover:text-stone-900">
                  <ExternalLink className="h-4 w-4" />
                </a>
              </Tooltip>
              <Button variant="ghost" size="icon-sm" onClick={() => setLightboxTarget(null)} aria-label={tt.common.close}><X className="h-4 w-4" /></Button>
            </div>
            <div className="flex min-h-0 flex-1 items-center justify-center overflow-auto bg-stone-50 p-3">
              <LightboxImage url={activeLightbox.url} name={activeLightbox.name} />
            </div>
          </DialogContent>
        )}
      </Dialog>
    </div>
  );
}
