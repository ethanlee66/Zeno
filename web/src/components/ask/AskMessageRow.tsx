import { memo, useMemo, useState, type ReactNode } from "react";
import {
  CircleAlert, CornerDownRight, Layers, LoaderCircle, Timer, Wrench,
  type LucideIcon,
} from "lucide-react";
import { tr, useT } from "../../i18n";
import { formatCompact, formatDuration, formatNumber } from "../../i18n/format";
import type {
  ChatPermissionDecision, ChatPermissionMode, Draft, TokenUsage,
} from "../../types";
import { cn } from "../../utils/cn";
import { formatStamp } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { ReplyActions } from "../composer/ReplyActions";
import { UserMessageActions } from "../composer/UserMessageActions";
import { MarkdownBody } from "../MarkdownBody";
import { useReplyImages, type ReplyImages } from "../ReplyPictures";
import { Badge, Tooltip } from "../ui";
import type { LogoSign } from "../../logo/logoLine";
import { SpeakerLogo } from "./crews/SpeakerLogo";
import { HtmlViews } from "../html-view/HtmlViews";
import { AgentProcessPanel } from "./AgentProcessPanel";
import { BubbleFile, BubbleThumb } from "./AskComposerParts";
import { imageAttachments } from "./chatAttachments";
import { extractChoice } from "./choice";
import { ChoiceCard, choiceStateOf } from "./ChoiceCard";
import { DraftCard } from "./DraftCard";
import { formatChatPermissionMode } from "./engineDisplay";
import { PermissionCard } from "./PermissionCard";
import { SelectableRow } from "./SelectableRow";
import { steerCut } from "./ShareCards";
import { eventKindLabel, isShareable } from "./ShareImage";
import { extractConfiguredSources, SourceSetupCard } from "./SourceSetupCard";
import { isDispatchItem, legacyRows } from "./legacyRows";
import { OldTaskRows, SubagentGroup, SubagentReport } from "./SubagentGroup";
import type { AskMessage, AskSteer } from "./useAskZeno";

const formatRunMeta = (m: AskMessage) => [
  m.engine, m.model, m.chatPermissionMode && formatChatPermissionMode(m.chatPermissionMode),
  typeof m.durationSeconds === "number" && m.durationSeconds > 0 && tr().ask.tookSeconds(formatDuration(m.durationSeconds)),
].filter(Boolean).join(" · ");

const fmtTok = (n: number) => formatCompact(n);
const fmtDur = (s: number) => formatDuration(s);
const HEAVY_TURN_TOKENS = 1_000_000;
const fmtInt = (n: number) => formatNumber(n);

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
        <span className="flex h-1.5 overflow-hidden rounded-full bg-white/15" aria-hidden="true">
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

function RunCost({ m }: { m: AskMessage }) {
  const t = useT().ask.cost;
  const u = m.usage;
  const totalIn = u ? u.input_tokens + u.cache_read_tokens + u.cache_write_tokens : 0;
  const steps = m.toolCalls?.length ?? 0;
  const duration = typeof m.durationSeconds === "number" && m.durationSeconds > 0 ? m.durationSeconds : undefined;
  const cachePct = totalIn && u ? Math.round((u.cache_read_tokens / totalIn) * 100) : 0;
  const heavy = totalIn >= HEAVY_TURN_TOKENS;
  const segs: { key: string; Icon: LucideIcon; text: string; sub?: string }[] = [
    ...(totalIn ? [{ key: "tok", Icon: Layers, text: fmtTok(totalIn), sub: cachePct >= 5 ? t.cache(cachePct) : undefined }] : []),
    // With steps, the line above the answer already gives the time.
    ...(duration && !steps ? [{ key: "dur", Icon: Timer, text: fmtDur(duration) }] : []),
  ];
  if (!segs.length) return null;
  return (
    <Tooltip content={<RunCostDetail u={u} steps={steps} duration={duration} />} side="top">
      <span
        className={cn(
          "inline-flex cursor-default items-center gap-2 text-xs tabular-nums transition-colors",
          heavy ? "text-amber-700" : "text-ink-3 hover:text-ink-2",
        )}
        aria-label={t.aria(segs.map((s) => [s.text, s.sub].filter(Boolean).join(" ")))}
      >
        {segs.map(({ key, Icon, text, sub }) => (
          <span key={key} className="inline-flex items-center gap-1">
            <Icon className="h-3 w-3 shrink-0 opacity-70" aria-hidden="true" />
            <span>{text}</span>
            {sub && <span className="opacity-60">{sub}</span>}
          </span>
        ))}
      </span>
    </Tooltip>
  );
}

/** It greets once, not each time a new thread is opened. */
let greeted = false;
const markGreeted = () => { greeted = true; };

export function InteractiveZenoButton({ size, busy, label, className, glow, greets = false, logoClassName }: {
  size: number; busy: boolean; label: string; className: string; glow?: boolean; greets?: boolean; logoClassName?: string;
}) {
  const [greeting] = useState(() => greets && !greeted);
  const [hovered, setHovered] = useState(false);
  const [poke, setPoke] = useState(0);
  return (
    <button ref={greeting ? markGreeted : undefined} type="button" onClick={() => setPoke((n) => n + 1)} onMouseEnter={() => setHovered(true)} onMouseLeave={() => setHovered(false)} aria-label={label} className={className}>
      {glow && <span aria-hidden="true" className="pointer-events-none absolute inset-0 rounded-full bg-[radial-gradient(circle,rgba(246,206,130,0.28)_0%,rgba(246,206,130,0)_72%)]" />}
      <SpeakerLogo size={size} busy={busy} hovered={hovered} pokeSignal={poke} initialReaction={greeting ? "happy_orbit" : undefined} className={logoClassName} />
    </button>
  );
}

function ZenoMessageRow({ compact, running = false, sign, as: Tag = "div", animate = false, children }: {
  compact: boolean; running?: boolean; sign?: LogoSign; as?: "div" | "article"; animate?: boolean; children: ReactNode;
}) {
  return (
    <Tag className={`flex items-start ${compact ? "gap-2" : "gap-2.5 sm:gap-3"}`} style={animate ? { animation: "fade-up 280ms var(--ease-out-strong) both" } : undefined}>
      <div className="shrink-0 pt-0.5"><SpeakerLogo size={compact ? 24 : 28} animated={running} busy={running} sign={sign} trackCursor={false} /></div>
      <div className="min-w-0 flex-1">{children}</div>
    </Tag>
  );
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

function ReplyBody({ body, steers, images, running, onMsgId }: { body: string; steers?: AskSteer[]; images?: ReplyImages; running: boolean; onMsgId?: (id: string) => void }) {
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
          {p.text.trim() && <MarkdownBody markdown={p.text} onMessageId={onMsgId} images={images} className="text-sm leading-[1.7] text-ink" />}
          {p.marks.map((s) => <SteerMarker key={s.key} steer={s} />)}
        </div>
      ))}
      {running && body && <span aria-hidden="true" className="bui-caret" />}
      {pending.map((s) => <SteerMarker key={s.key} steer={s} />)}
    </div>
  );
}

export interface MessageCtx {
  onMsgId?: (id: string) => void;
  domainShort: (id: string) => string | undefined;
  /** Puts an answer picked on a shown page into the message box. */
  draftReply: (text: string) => void;
  /** Opens a sent message in the message box to change it. */
  editMessage: (id: string) => void;
  /** Sends the owner's message of the latest (failed) reply again. */
  retryLast: () => void;
  decidePermission: (requestId: string, decision: ChatPermissionDecision, extra?: { answers?: Record<string, string>; reason?: string }) => Promise<void>;
  updateDraft: (next: Draft) => void;
  stopBackgroundRun: (messageId: string, runSessionId: string) => Promise<void>;
  openBrainSettings: () => void;
  onToast: ToastFn;
  onTodoChanged: () => void;
  toggleSelect: (id: string) => void;
  startShare: (id: string) => void;
  saveToObsidian: (id: string, body: string) => void;
  openImage: (messageId: string, index: number) => void;
  handoffToSession: (messageId: string) => Promise<boolean>;
  sessionId: () => string | undefined;
  syncSubagents: (sessionId: string, followupStarted: boolean) => void;
}

function HandoffButton({ m, ctx }: { m: AskMessage; ctx: MessageCtx }) {
  const t = useT().ask.heavy;
  const [busy, setBusy] = useState(false);
  return (
    <Tooltip content={t.handoffNowTip}>
      <button
        type="button" disabled={busy}
        onClick={() => { setBusy(true); void ctx.handoffToSession(m.id).finally(() => setBusy(false)); }}
        className="inline-flex items-center gap-1 rounded-chip px-1.5 py-0.5 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink disabled:opacity-50"
      >
        {busy ? <LoaderCircle className="h-3 w-3 animate-spin" /> : <Wrench className="h-3 w-3" />}
        <span>{t.handoffNow}</span>
      </button>
    </Tooltip>
  );
}

export interface MessageItemProps {
  m: AskMessage; replyText: string | undefined; canRetry: boolean;
  /** The message's questions are shown in `QuestionPanel` above the message box, so not repeated inside the reply. */
  asking?: boolean;
  isCompact: boolean; chatPermissionMode: ChatPermissionMode; ctx: MessageCtx;
  selecting: boolean; selected: boolean; staggerOrder: number;
  editDisabled: boolean;
  /** This message is open in the message box. */
  editing: boolean;
  /** What the owner can do with the result of this reply. */
  next?: ReactNode;
}

export const MessageItem = memo(function MessageItem({ selecting, selected, staggerOrder, ...props }: MessageItemProps) {
  const { m, ctx } = props;
  return (
    <SelectableRow selecting={selecting} selectable={isShareable(m)} selected={selected} onToggle={() => ctx.toggleSelect(m.id)} staggerOrder={staggerOrder}>
      <MessageBody {...props} />
    </SelectableRow>
  );
});

function MessageBody({ m, replyText, asking = false, canRetry, isCompact, chatPermissionMode, ctx, editDisabled, editing, next }: Omit<MessageItemProps, "selecting" | "selected" | "staggerOrder">) {
  const tt = useT(), tc = tt.common, ta = tt.ask, t = ta.message;
  const isAsst = m.role === "assistant", running = m.status === "running";
  const parsed = useMemo(() => (isAsst ? extractChoice(m.content, running) : null), [isAsst, m.content, running]);
  const body = parsed?.body ?? m.content;
  const choices = parsed?.choices ?? [];
  const images = useReplyImages(ctx.sessionId(), m.images, running);
  const oldRows = useMemo(() => legacyRows(m), [m]);
  const configuredSources = useMemo(() => (isAsst ? extractConfiguredSources(m.toolCalls, m.runDomain) : []), [isAsst, m.toolCalls, m.runDomain]);
  let sign: LogoSign | undefined = running ? undefined : "done";
  if (m.status === "error") sign = "failed";
  else if (m.permissions?.some((p) => p.status === "pending") || (!running && choices.length > 0 && replyText === undefined)) sign = "waiting";
  const eventShort = m.eventDomain ? ctx.domainShort(m.eventDomain) : undefined;
  const clock = formatStamp(m.at);
  if (m.role === "system_event" && oldRows.length > 0) {
    return (
      <ZenoMessageRow compact={isCompact}>
        <div className="space-y-1">
          <OldTaskRows rows={oldRows} />
          <div className="pr-1 text-right text-2xs tabular-nums text-stone-400">{clock}</div>
        </div>
      </ZenoMessageRow>
    );
  }
  if (m.role === "system_event") {
    return (
      <ZenoMessageRow compact={isCompact}>
        <div className="space-y-2 rounded-xl border border-stone-200/85 bg-page px-3.5 py-2.5">
          <div className="flex items-center gap-2 text-xs text-stone-500">
            <Badge tone="neutral">{eventKindLabel(m.eventKind)}</Badge>
            {eventShort !== undefined && <span className="font-medium text-stone-600">{eventShort}</span>}
            <span className="ml-auto tabular-nums">{clock}</span>
          </div>
          <div className="text-sm leading-relaxed text-stone-700"><MarkdownBody markdown={m.content} onMessageId={ctx.onMsgId} images={images} /></div>
        </div>
      </ZenoMessageRow>
    );
  }
  if (m.role === "subagent_report") {
    return (
      <ZenoMessageRow compact={isCompact}>
        <SubagentReport spawns={m.spawns ?? []} digest={m.content} clock={clock} hint={m.origin === "subagents" ? t.fromSubagents : null} />
      </ZenoMessageRow>
    );
  }
  if (m.role === "user") {
    const thumb = isCompact ? "size-16" : "size-24";
    const originHint = m.channel === "feishu_bot" || m.origin === "feishu_bot" ? t.fromFeishu : m.channel === "schedule" || m.origin === "schedule" ? t.fromSchedule : m.origin === "queue" ? t.fromQueue : m.origin === "subagents" ? t.fromSubagents : null;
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
        {m.content && <div className="bui-user-bubble">{m.content}</div>}
        <div className="flex items-center gap-1">
          <UserMessageActions
            text={m.content} at={originHint ? undefined : m.at} editDisabled={editDisabled}
            onEdit={m.editable && !editing ? () => ctx.editMessage(m.id) : undefined}
          />
          {originHint && <span className="pr-1 text-xs text-ink-3">{originHint} · {clock}</span>}
        </div>
      </div>
    );
  }
  return (
    <ZenoMessageRow compact={isCompact} running={running} sign={sign} as="article" animate>
      <div className={cn("space-y-2.5", !running && "pt-0.5")}>
        <AgentProcessPanel
          toolCalls={m.toolCalls ?? []}
          thoughts={m.thoughts}
          running={running}
          hasText={Boolean(m.content)}
          hasError={m.status === "error"}
          durationSeconds={!running ? m.durationSeconds : undefined}
          startedAt={m.at}
          headerExtra={running && !m.handedOff ? <HandoffButton m={m} ctx={ctx} /> : undefined}
        />
        {m.spawns?.some(isDispatchItem) && (
          <SubagentGroup spawns={m.spawns} runId={m.runId} sessionId={ctx.sessionId()} onSync={ctx.syncSubagents} />
        )}
        {!!m.permissions?.length && (
          <div className="space-y-2">{m.permissions.map((p) => <PermissionCard key={p.request_id} permission={p} onDecide={(id, d, extra) => void ctx.decidePermission(id, d, extra)} />)}</div>
        )}
        <HtmlViews toolCalls={m.toolCalls} sessionId={ctx.sessionId()} onReply={ctx.draftReply} />
        {m.steers?.length ? <ReplyBody body={body} steers={m.steers} images={images} running={running} onMsgId={ctx.onMsgId} /> : body && (
          <div className="min-w-0">
            <MarkdownBody markdown={body} onMessageId={ctx.onMsgId} images={images} className="text-sm leading-[1.7] text-ink" />
            {running && <span aria-hidden="true" className="bui-caret" />}
          </div>
        )}
        {!asking && choices.map((c, i) => <ChoiceCard key={i} choice={c} state={choiceStateOf(choices, i, replyText)} compact={isCompact} fold />)}
        {next}
        {configuredSources.length > 0 && (
          <div className="space-y-2 pt-1">
            {configuredSources.map((target) => (
              <SourceSetupCard key={`${target.domain}:${target.kind}`} target={target} onToast={ctx.onToast} onSynced={ctx.onTodoChanged} />
            ))}
          </div>
        )}
        {oldRows.length > 0 && <OldTaskRows rows={oldRows} />}
        {!!m.drafts?.length && (
          <div className="space-y-2 pt-1">{m.drafts.map((d) => <DraftCard key={d.id} draft={d} onUpdated={ctx.updateDraft} onToast={ctx.onToast} />)}</div>
        )}
        {m.status === "error" && m.errorText && (
          <div role="alert" className="flex items-start gap-2 rounded-card border border-rose-200 bg-red-tint px-3.5 py-2.5 text-xs leading-relaxed text-red">
            <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <div className="min-w-0 flex-1">
              <span>{m.errorText}</span>
              {m.busySessionId && <button type="button" onClick={() => void ctx.stopBackgroundRun(m.id, m.busySessionId!)} className="ml-2 font-medium underline transition hover:opacity-80">{t.stop}</button>}
              {canRetry && !m.busySessionId && <button type="button" onClick={ctx.retryLast} className="ml-2 font-medium underline transition hover:opacity-80">{tc.retry}</button>}
              {!m.busySessionId && m.errorCode === "permission_denied" && chatPermissionMode !== "full_access" && (
                <button type="button" onClick={ctx.openBrainSettings} className="ml-2 font-medium underline transition hover:opacity-80">{t.goPermission}</button>
              )}
            </div>
          </div>
        )}
        {!running && (m.content || m.errorText || m.engine) && (
          <footer className="flex flex-wrap items-center gap-2.5 pt-0.5 text-xs text-ink-3">
            <span className="inline-flex items-center gap-1">
              <ReplyActions text={body} onSaveNote={() => ctx.saveToObsidian(m.id, body)} onShare={() => ctx.startShare(m.id)} />
            </span>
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
