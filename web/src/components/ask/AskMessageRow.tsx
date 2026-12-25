import { memo, useMemo, useState, type ReactNode } from "react";
import { motion } from "motion/react";
import {
  BookMarked, ChevronDown, CircleAlert, CircleCheck, CornerDownRight, Layers, LoaderCircle, Share, Timer, Wrench,
  type LucideIcon,
} from "lucide-react";
import { tr, useT } from "../../i18n";
import { formatCompact, formatDuration, formatNumber } from "../../i18n/format";
import type {
  ActionProposal, ChatPermissionDecision, ChatPermissionMode, DomainId, Draft,
  TaskGroupView, TokenUsage,
} from "../../types";
import { cn } from "../../utils/cn";
import { formatStamp, useCopyFeedback } from "../../utils/common";
import { EASE_OUT } from "../../utils/motion";
import type { ToastFn } from "../../utils/useTodoActions";
import { MarkdownBody } from "../MarkdownBody";
import { SessionApprovalCard } from "../SessionApprovalCard";
import {
  Badge, Button, Checkbox, Collapsible, CopyIcon, Popover, PopoverContent, PopoverTrigger, Select, Tooltip,
  type SelectOption,
} from "../ui";
import { ZenoLogo } from "../ZenoLogo";
import { HtmlViews } from "../html-view/HtmlViews";
import { AgentProcessPanel } from "./AgentProcessPanel";
import { BubbleFile, BubbleThumb } from "./AskComposerParts";
import { imageAttachments } from "./chatAttachments";
import { choiceReply, chosenOptionId, extractChoice } from "./choice";
import { ChoiceCard, type ChoiceState } from "./ChoiceCard";
import { DraftCard } from "./DraftCard";
import { formatChatPermissionMode } from "./engineDisplay";
import { PermissionCard } from "./PermissionCard";
import { steerCut } from "./ShareCards";
import { eventKindLabel, isShareable } from "./ShareImage";
import { extractConfiguredSources, SourceSetupCard } from "./SourceSetupCard";
import type { SpawnCardTarget } from "./SpawnCardDrawer";
import { SubagentGroup, SubagentReport } from "./SubagentGroup";
import { TaskGroupCard } from "./TaskGroupCard";
import type { AskMessage, AskSteer, HandoffResult } from "./useAskZeno";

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
            {i > 0 && <span className={cn("mx-1.5 h-2.5 w-px", heavy ? "bg-amber-300/70" : "bg-line")} aria-hidden="true" />}
            <Icon className="h-3 w-3 shrink-0 opacity-70" aria-hidden="true" />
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
  const resolved = label ?? t.copyContent;
  return (
    <Tooltip content={resolved}>
      <button type="button" onClick={() => copy(text)} aria-label={resolved} className={`inline-flex items-center gap-1 rounded-chip px-1.5 py-1 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink ${className}`}>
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

export function InteractiveZenoButton({ size, busy, label, className, glow, logoClassName }: {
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
      {running && body && <span aria-hidden="true" className="bui-caret" />}
      {pending.map((s) => <SteerMarker key={s.key} steer={s} />)}
    </div>
  );
}

export interface MessageCtx {
  onMsgId?: (id: string) => void;
  domLabel: (id?: string) => string | undefined;
  domainShort: (id: string) => string | undefined;
  runPrompt: (prompt: string) => void;
  /** Puts an answer picked on a shown page into the message box. */
  draftReply: (text: string) => void;
  /** Sends the owner's message of the latest (failed) reply again. */
  retryLast: () => void;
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
  sessionId: () => string | undefined;
  openSpawnCard: (target: SpawnCardTarget) => void;
  syncSubagents: (sessionId: string, followupStarted: boolean) => void;
  domainOptions: SelectOption<DomainId>[];
}

const renderProposals = (ctx: MessageCtx, compact: boolean, list: ActionProposal[], fallbackDom?: string, cls = "space-y-2 pt-1") =>
  list.length > 0 && (
    <div className={cls}>
      {list.map((p) => (
        <SessionApprovalCard
          key={p.id} proposal={p} domainLabel={ctx.domLabel(p.domain) || fallbackDom} compact={compact} foldFinished
          onUpdated={ctx.updateProposal} onCloned={ctx.updateProposal} onToast={ctx.onToast} onTodoChanged={ctx.onTodoChanged}
          onFollowupSync={(started) => { const sid = ctx.sessionId(); if (sid) ctx.syncSubagents(sid, started); }}
        />
      ))}
    </div>
  );

function QuickHandoffControl({ m, ctx }: { m: AskMessage; ctx: MessageCtx }) {
  const tt = useT(), t = tt.ask.heavy;
  const [open, setOpen] = useState(false);
  const [domain, setDomain] = useState<DomainId>("");
  const [busy, setBusy] = useState(false);
  // Single-space mode: the sole domain is the handoff target, so there is never a domain picker.
  const soleDomain = ctx.domainOptions.length === 1 ? ctx.domainOptions[0].value : undefined;
  const needsPick = !soleDomain && (!m.runDomain || m.runDomain === "all");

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
          type="button" disabled={busy} onClick={() => void submit(m.runDomain && m.runDomain !== "all" ? undefined : soleDomain)}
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

/** The group's card above already shows the result, so its "done" event is one line; the summary opens on click. */
function GroupDoneLine({ goal, clock, content, compact, onMsgId }: { goal: string; clock: string; content: string; compact: boolean; onMsgId?: (id: string) => void }) {
  const t = useT().ask.message;
  const [open, setOpen] = useState(false);
  return (
    <div className={compact ? "pl-8" : "pl-10"}>
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className="flex w-full min-w-0 items-center gap-2 text-left text-xs text-ink-3 transition hover:text-ink-2">
        <CircleCheck className="h-3.5 w-3.5 shrink-0 text-emerald-600" aria-hidden="true" />
        <span className="min-w-0 truncate">{t.groupDone(goal)}</span>
        <ChevronDown className={cn("h-3.5 w-3.5 shrink-0 transition-transform", open && "rotate-180")} aria-hidden="true" />
        <span className="ml-auto shrink-0 tabular-nums">{clock}</span>
      </button>
      <Collapsible open={open} mountOnFirstOpen>
        <MarkdownBody markdown={content} onMessageId={onMsgId} className="pt-2 text-sm leading-relaxed text-ink-2" />
      </Collapsible>
    </div>
  );
}

export interface MessageItemProps {
  m: AskMessage; latest: boolean; replyText: string | undefined; streaming: boolean; canRetry: boolean;
  /** Goal of the task group a `task_group_done` event reports on, when this chat already shows its card. */
  groupGoal?: string;
  isCompact: boolean; chatPermissionMode: ChatPermissionMode; ctx: MessageCtx;
  selecting: boolean; selected: boolean; staggerOrder: number;
}

function selectRowTone(selectable: boolean, selected: boolean): string {
  if (!selectable) return "opacity-45";
  if (selected) return "cursor-pointer bg-amber-50/80 ring-1 ring-amber-200/90";
  return "cursor-pointer hover:bg-stone-100/80";
}

export const MessageItem = memo(function MessageItem({ selecting, selected, staggerOrder, ...props }: MessageItemProps) {
  const t = useT().ask.shareBar;
  const { m, ctx } = props;
  const selectable = selecting && isShareable(m);
  return (
    <div
      data-msg=""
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

function MessageBody({ m, latest, replyText, streaming, canRetry, groupGoal, isCompact, chatPermissionMode, ctx }: Omit<MessageItemProps, "selecting" | "selected" | "staggerOrder">) {
  const tt = useT(), tc = tt.common, ta = tt.ask, t = ta.message;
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
  const configuredSources = useMemo(() => (isAsst ? extractConfiguredSources(m.toolCalls, m.runDomain) : []), [isAsst, m.toolCalls, m.runDomain]);
  const eventShort = m.eventDomain ? ctx.domainShort(m.eventDomain) : undefined;
  const clock = formatStamp(m.at);
  if (m.role === "system_event" && (m.proposals ?? []).length > 0) {
    return (
      <ZenoMessageRow compact={isCompact}>
        <div className="space-y-1">
          {renderProposals(ctx, isCompact, m.proposals ?? [], ctx.domLabel(m.eventDomain), "space-y-2")}
          <div className="pr-1 text-right text-2xs tabular-nums text-stone-400">{clock}</div>
        </div>
      </ZenoMessageRow>
    );
  }
  if (m.role === "system_event" && groupGoal !== undefined) {
    return <GroupDoneLine goal={groupGoal} clock={clock} content={m.content} compact={isCompact} onMsgId={ctx.onMsgId} />;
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
          <div className="text-sm leading-relaxed text-stone-700"><MarkdownBody markdown={m.content} onMessageId={ctx.onMsgId} /></div>
        </div>
      </ZenoMessageRow>
    );
  }
  if (m.role === "subagent_report") {
    return (
      <ZenoMessageRow compact={isCompact}>
        <SubagentReport spawns={m.spawns ?? []} digest={m.content} clock={clock} hint={m.origin === "subagents" ? t.fromSubagents : null} runId={m.runId} onOpenCard={ctx.openSpawnCard} />
      </ZenoMessageRow>
    );
  }
  if (m.role === "user") {
    const thumb = isCompact ? "size-16" : "size-24";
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
      <div className={cn("space-y-2.5", !running && "pt-0.5")}>
        <AgentProcessPanel
          toolCalls={m.toolCalls ?? []}
          thoughts={m.thoughts}
          running={running}
          hasText={Boolean(m.content)}
          hasError={m.status === "error"}
          durationSeconds={!running ? m.durationSeconds : undefined}
          startedAt={m.at}
          headerExtra={running && !m.handedOff ? <QuickHandoffControl m={m} ctx={ctx} /> : undefined}
        />
        {!!m.spawns?.length && (
          <SubagentGroup spawns={m.spawns} runId={m.runId} sessionId={ctx.sessionId()} onOpenCard={ctx.openSpawnCard} onToast={ctx.onToast} onSync={ctx.syncSubagents} />
        )}
        {!!m.permissions?.length && (
          <div className="space-y-2">{m.permissions.map((p) => <PermissionCard key={p.request_id} permission={p} onDecide={(id, d) => void ctx.decidePermission(id, d)} />)}</div>
        )}
        <HtmlViews toolCalls={m.toolCalls} sessionId={ctx.sessionId()} onReply={ctx.draftReply} />
        {m.steers?.length ? <ReplyBody body={body} steers={m.steers} running={running} onMsgId={ctx.onMsgId} /> : body && (
          <div className="min-w-0">
            <MarkdownBody markdown={body} onMessageId={ctx.onMsgId} className="text-sm leading-[1.7] text-ink" />
            {running && <span aria-hidden="true" className="bui-caret" />}
          </div>
        )}
        {choice && choiceState && (
          <ChoiceCard choice={choice} state={choiceState} clickable={latest && !streaming} compact={isCompact} foldAnswered onPick={(o) => { if (!streaming) ctx.runPrompt(choiceReply(o)); }} />
        )}
        {configuredSources.length > 0 && (
          <div className="space-y-2 pt-1">
            {configuredSources.map((target) => (
              <SourceSetupCard key={`${target.domain}:${target.kind}`} target={target} onToast={ctx.onToast} onSynced={ctx.onTodoChanged} />
            ))}
          </div>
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
              {canRetry && !m.busySessionId && <button type="button" onClick={ctx.retryLast} className="ml-2 font-medium underline transition hover:opacity-80">{tc.retry}</button>}
              {!m.busySessionId && m.errorCode === "permission_denied" && chatPermissionMode !== "full_access" && (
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
