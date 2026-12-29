import { memo, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle, Bot, CheckCircle2, ChevronRight, CirclePlay, ExternalLink, FileCode2,
  FilePenLine, FileText, GitBranch, Hourglass, Loader2, Maximize2, Minimize2, RefreshCw,
  Sparkles, Workflow, X,
} from "lucide-react";
import { useDomains } from "../domains";
import { useT } from "../i18n";
import type { ActionProposal, ReplyImage } from "../types";
import { useCopyFeedback } from "../utils/common";
import { stripMarkdownToPlain } from "../utils/richText";
import { buildAgentTraceSteps } from "./ask/agentTraceHelpers";
import { formatModelDisplay, getEffortDisplay, ProviderIcon } from "./ask/engineDisplay";
import { MarkdownBody } from "./MarkdownBody";
import { useReplyImages } from "./ReplyPictures";
import {
  buildTurnGroups, deriveElapsedSeconds, formatArgValue, formatElapsedClock,
  formatStepDuration, type StepIconKind, type TimelineToolStep,
} from "./sessionDetailHelpers";
import { stripNextInput } from "./session/nextInput";
import { waitingCall } from "./session/turnParts";
import { ExtLink } from "./sources/AuthBannerBits";
import { isSessionStateActive, useSessionDetailStream } from "./useSessionDetailStream";
import { Button, Collapsible, CopyIcon, Dialog, DialogDescription, DialogTitle, SheetContent, Skeleton, Tooltip } from "./ui";

export interface SessionDetailDrawerProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  proposal: ActionProposal;
  domainLabel?: string;
  canOpenExternal?: boolean;
  onOpenExternal?: () => void;
  /** Called once when an active session transitions to a terminal state while the drawer is open. */
  onSessionSettled?: () => void;
}

function StepKindIcon({ kind }: { kind: StepIconKind }) {
  if (kind === "read") return <FileText className="h-3.5 w-3.5 text-stone-500" aria-hidden="true" />;
  if (kind === "write") return <FilePenLine className="h-3.5 w-3.5 text-stone-600" aria-hidden="true" />;
  if (kind === "think") return <Sparkles className="h-3.5 w-3.5 text-indigo-500" aria-hidden="true" />;
  return <CirclePlay className="h-3.5 w-3.5 text-stone-600" aria-hidden="true" />;
}

/** Isolated 1-second clock tick so running timers never trigger full drawer / timeline re-renders. */
function useLiveTick(active: boolean): number {
  const [nowMs, setNowMs] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNowMs(Date.now());
    const id = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [active]);
  return nowMs;
}

const RunningStepTimer = memo(function RunningStepTimer({ startedTs }: { startedTs: string }) {
  const nowMs = useLiveTick(true);
  const text = formatStepDuration(undefined, startedTs, true, nowMs);
  return text ? <span>{text}</span> : null;
});

/** Code/detail preview card with a faded bottom edge and "Show full content" toggle. */
const DetailPreviewBox = memo(function DetailPreviewBox({ title, content, monospace = true, session, images, running }: {
  title: string; content: string; monospace?: boolean;
  /** The runner session of a reply, its pictures, and whether it is still being written. */
  session?: string; images?: ReplyImage[]; running?: boolean;
}) {
  const td = useT().verify.card.detail;
  const copy = useCopyFeedback(1400);
  const [expanded, setExpanded] = useState(false);
  const lines = content.split("\n");
  const pictures = useReplyImages(session, images, running);
  const isLong = lines.length > 9 || content.length > 480;

  return (
    <div className="space-y-1.5">
      <div className="overflow-hidden rounded-xl border border-stone-200/80 bg-white">
        <div className="flex items-center justify-between gap-2 border-b border-stone-100 px-3 py-1.5">
          <span className="inline-flex min-w-0 items-center gap-1.5 text-xs font-medium text-stone-500">
            <FileCode2 className="h-3.5 w-3.5 shrink-0 text-amber-600" aria-hidden="true" />
            <span className="truncate font-mono">{title}</span>
          </span>
          <Tooltip content={copy.copied ? td.copied : td.copyOutput}>
            <Button variant="ghost" size="icon-xs" aria-label={td.copyOutput} onClick={() => copy.copy(content)} className="text-stone-400 hover:text-stone-700">
              <CopyIcon copied={copy.copied} className="h-3.5 w-3.5" />
            </Button>
          </Tooltip>
        </div>
        <div className={!expanded && isLong ? "relative max-h-48 overflow-hidden px-3.5 py-2.5" : "px-3.5 py-2.5"}>
          {monospace ? (
            <pre className="overflow-x-auto whitespace-pre-wrap break-words font-mono text-xs leading-relaxed text-stone-700">{content}</pre>
          ) : (
            <MarkdownBody markdown={content} compact images={pictures} className="text-xs leading-relaxed text-stone-700" />
          )}
          {!expanded && isLong && (
            <div aria-hidden="true" className="pointer-events-none absolute inset-x-0 bottom-0 h-12 bg-gradient-to-t from-white via-white/85 to-transparent" />
          )}
        </div>
      </div>
      {isLong && (
        <button
          type="button"
          onClick={() => setExpanded((v) => !v)}
          className="cursor-pointer rounded px-1 py-0.5 text-xs font-medium text-stone-500 transition hover:text-stone-900 focus-visible:ring-2 focus-visible:ring-indigo-500/40"
        >
          {expanded ? td.collapseFull : td.showFull}
        </button>
      )}
    </div>
  );
});

const ToolStepRow = memo(function ToolStepRow({ step, defaultOpen = false }: { step: TimelineToolStep; defaultOpen?: boolean }) {
  const td = useT().verify.card.detail;
  const [open, setOpen] = useState(defaultOpen);
  const running = step.status === "running";
  const dotClass = running
    ? "bg-sky-500 animate-pulse"
    : step.status === "error"
      ? "bg-rose-500"
      : "bg-emerald-500";
  const staticDuration = !running ? formatStepDuration(step.durationMs, step.startedTs, false, 0) : "";
  const argEntries = useMemo(
    () => Object.entries(step.arguments ?? {}).filter(([, v]) => v !== undefined && v !== null && v !== ""),
    [step.arguments],
  );
  const hasDetail = argEntries.length > 0 || Boolean(step.summary);

  const detailText = useMemo(() => {
    const parts: string[] = [];
    if (argEntries.length > 0) {
      parts.push(argEntries.map(([k, v]) => `${k}: ${formatArgValue(v)}`).join("\n"));
    }
    if (step.summary) {
      parts.push(argEntries.length > 0 ? `\n--- ${td.outputLabel} ---\n${step.summary}` : step.summary);
    }
    return parts.join("\n");
  }, [argEntries, step.summary, td.outputLabel]);

  return (
    <div>
      <button
        type="button"
        disabled={!hasDetail}
        aria-expanded={hasDetail ? open : undefined}
        onClick={() => hasDetail && setOpen((v) => !v)}
        className={`flex w-full items-center gap-3 rounded-xl px-2 py-2.5 text-left transition focus-visible:ring-2 focus-visible:ring-indigo-500/40 ${hasDetail ? "cursor-pointer hover:bg-stone-100/80" : "cursor-default"}`}
      >
        <span className="relative flex size-8 shrink-0 items-center justify-center rounded-full border border-stone-200/80 bg-white">
          <StepKindIcon kind={step.icon} />
          <span aria-hidden="true" className={`absolute -top-0.5 -right-0.5 size-2.5 rounded-full ring-2 ring-white ${dotClass}`} />
        </span>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-sm font-medium text-stone-900">
            {step.chip ? `${step.label} · ${step.chip}` : step.label}
          </span>
          {step.subtitle && (
            <span className={`mt-0.5 block truncate text-xs text-stone-500 ${step.monoChip && step.subtitle === step.chip ? "font-mono" : ""}`}>
              {step.summary ? step.summary.split("\n")[0] : step.subtitle}
            </span>
          )}
        </span>
        <span className="flex shrink-0 items-center gap-1.5 text-xs tabular-nums text-stone-400">
          {running ? <RunningStepTimer startedTs={step.startedTs} /> : staticDuration && <span>{staticDuration}</span>}
          {hasDetail && (
            <ChevronRight className={`h-3.5 w-3.5 transition-transform duration-150 ${open ? "rotate-90 text-stone-600" : ""}`} aria-hidden="true" />
          )}
        </span>
      </button>
      {hasDetail && (
        <Collapsible open={open}>
          <div className="pb-2 pl-11 pr-2 pt-1">
            <DetailPreviewBox title={step.name} content={detailText} />
          </div>
        </Collapsible>
      )}
    </div>
  );
});

interface SessionFooterProps {
  open: boolean;
  isActive: boolean;
  isFailed: boolean;
  startedAt: string;
  endedAt?: string;
  fallbackSec?: number;
  branchText: string;
  activeStep: TimelineToolStep | null;
  liveActivity: string;
  /** The session waits for the owner; `link`: where they answer. */
  waiting?: { link?: string };
  rawProvider: string;
  modelShort: string;
  effortLabel?: string;
}

const SessionFooter = memo(function SessionFooter({
  open, isActive, isFailed, startedAt, endedAt, fallbackSec, branchText, activeStep, liveActivity, waiting, rawProvider, modelShort, effortLabel,
}: SessionFooterProps) {
  const td = useT().verify.card.detail;
  const { open: openLabel } = useT().ask.htmlView;
  const nowMs = useLiveTick(open && isActive);
  const elapsedClock = formatElapsedClock(deriveElapsedSeconds(startedAt, endedAt, isActive, nowMs, fallbackSec));
  return (
    <div className="shrink-0 space-y-2.5 border-t border-stone-200/70 bg-stone-50/50 px-5 py-3.5">
      <div className="flex items-center justify-between gap-2 text-xs tabular-nums text-stone-400">
        <span>{isActive ? td.workedFor(elapsedClock) : td.totalDuration(elapsedClock)}</span>
        {branchText && (
          <span className="inline-flex max-w-[55%] items-center gap-1 truncate font-mono text-stone-400">
            <GitBranch className="h-3 w-3 shrink-0" aria-hidden="true" />
            <span className="truncate">{branchText}</span>
          </span>
        )}
      </div>

      {isActive && (
        <div className="flex items-center gap-2 text-sm text-stone-600">
          {waiting ? (
            <Hourglass className="h-4 w-4 shrink-0 text-stone-400" aria-hidden="true" />
          ) : activeStep ? (
            <Loader2 className="h-4 w-4 shrink-0 animate-spin text-indigo-500" aria-hidden="true" />
          ) : (
            <Sparkles className="h-4 w-4 shrink-0 text-stone-400" aria-hidden="true" />
          )}
          <span className="truncate">{liveActivity}</span>
          {waiting?.link && <span className="text-xs"><ExtLink href={waiting.link} label={openLabel} /></span>}
        </div>
      )}

      <div className="flex items-center gap-3 rounded-xl border border-stone-200/90 bg-white px-3.5 py-2.5">
        <ProviderIcon engine="local_cli" provider={rawProvider} size={20} />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="truncate text-sm font-semibold text-stone-900">{modelShort}</span>
            {effortLabel && (
              <span className="inline-flex items-center gap-1 text-xs font-medium text-stone-500">
                <span className="size-1.5 rounded-full bg-indigo-500" aria-hidden="true" />
                {effortLabel}
              </span>
            )}
          </div>
          <div className="text-xs tabular-nums text-stone-500">
            {isActive ? td.runningFor(elapsedClock) : isFailed ? td.failedIn(elapsedClock) : td.doneIn(elapsedClock)}
          </div>
        </div>
      </div>
    </div>
  );
});

export function SessionDetailDrawer({
  open, onOpenChange, proposal, domainLabel, canOpenExternal, onOpenExternal, onSessionSettled,
}: SessionDetailDrawerProps) {
  const tt = useT();
  const td = tt.verify.card.detail;
  const domains = useDomains();
  const [wide, setWide] = useState(false);
  const [promptExpanded, setPromptExpanded] = useState(false);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const pinnedBottomRef = useRef(true);
  const wasActiveRef = useRef(false);

  const stream = useSessionDetailStream(proposal.domain, proposal.id, open);
  const stateRaw = (stream.snapshot?.state ?? stream.snapshot?.status ?? proposal.receipt?.session_status ?? "").toLowerCase();
  const isActive = isSessionStateActive(stateRaw);
  const isFailed = !isActive && (stateRaw === "failed" || stateRaw === "error");
  const isCancelled = !isActive && (stateRaw === "cancelled" || stateRaw === "canceled" || stateRaw === "aborted");
  const isCompleted = !isActive && (stateRaw === "completed" || stateRaw === "done");

  useEffect(() => {
    if (!open) { wasActiveRef.current = false; return; }
    if (isActive) { wasActiveRef.current = true; }
    else if (wasActiveRef.current && (isCompleted || isFailed || isCancelled)) {
      wasActiveRef.current = false;
      onSessionSettled?.();
    }
  }, [open, isActive, isCompleted, isFailed, isCancelled, onSessionSettled]);

  const groups = useMemo(() => buildTurnGroups(stream.events, isActive, isFailed || isCancelled), [stream.events, isActive, isFailed, isCancelled]);
  const totalTools = useMemo(() => groups.reduce((s, g) => s + g.toolTotal, 0), [groups]);
  const activeTools = useMemo(() => groups.reduce((s, g) => s + g.toolActive, 0), [groups]);
  const doneTools = useMemo(() => groups.reduce((s, g) => s + g.toolDone, 0), [groups]);

  const startedAt = stream.snapshot?.started_at ?? stream.snapshot?.progress?.started_at ?? proposal.receipt?.executed_at ?? proposal.updated_at;
  const endedAt = stream.snapshot?.updated_at ?? proposal.receipt?.finished_at ?? undefined;

  const title = stripMarkdownToPlain(proposal.receipt?.title || proposal.payload.title) || proposal.payload.title;
  const promptText = proposal.payload.prompt?.trim() ?? "";
  const domText = domainLabel || domains.labelOf(proposal.domain);
  const repoText = proposal.payload.repo_name?.trim() || "";
  const branchText = stream.snapshot?.branch || proposal.receipt?.branch || "";
  const parentCtx = [domText, repoText, branchText].filter(Boolean).join(" · ");

  const rawModel = stream.snapshot?.model || proposal.receipt?.model || proposal.payload.model || "";
  const rawProvider = stream.snapshot?.provider || proposal.receipt?.provider || stream.runnerId || proposal.receipt?.runner_id || "";
  const modelDisplay = formatModelDisplay(rawModel, rawProvider || undefined);
  const effortVal = Object.values(proposal.payload.model_options ?? {})[0];
  const effort = effortVal ? getEffortDisplay(effortVal) : null;

  const activeStep = useMemo(() => {
    for (let i = groups.length - 1; i >= 0; i--) {
      const items = groups[i].items;
      for (let j = items.length - 1; j >= 0; j--) {
        const it = items[j];
        if (it.kind === "tool" && it.status === "running") return it;
      }
    }
    return null;
  }, [groups]);

  const waitingStep = useMemo(() => {
    const call = isActive ? waitingCall(stream.snapshot) : undefined;
    return call && buildAgentTraceSteps([call])[0];
  }, [isActive, stream.snapshot]);
  const statusText = waitingStep ? waitingStep.prefix : isActive ? td.running : isFailed ? td.failed : isCancelled ? td.cancelled : isCompleted ? td.completed : td.idle;
  const liveActivity = waitingStep
    ? waitingStep.prefix
    : activeStep
      ? td.executingNow(activeStep.chip ? `${activeStep.label} ${activeStep.chip}` : activeStep.label)
      : stream.snapshot?.progress?.current_label === "responding"
        ? td.respondingNow
        : td.thinkingNow;

  // Keep scrolled to bottom as new events stream in, unless the user scrolled up manually.
  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    pinnedBottomRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 64;
  };
  useEffect(() => {
    if (!open || !pinnedBottomRef.current) return;
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [open, stream.events.length, stream.snapshot?.messages?.length]);

  const messages = stream.snapshot?.messages ?? [];
  const sessionId = stream.sessionId || undefined;
  const imagesByTurn = useMemo(() => {
    const byTurn = new Map<number, ReplyImage[]>();
    for (const m of stream.snapshot?.messages ?? []) {
      if (m.role === "assistant" && m.turn && m.images?.length) byTurn.set(m.turn, [...(byTurn.get(m.turn) ?? []), ...m.images]);
    }
    return byTurn;
  }, [stream.snapshot?.messages]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side="right"
        aria-label={td.drawerAria}
        className={`z-[70] bg-stone-50/40 ${wide ? "max-w-[820px]" : "max-w-[540px]"} transition-[max-width] duration-200`}
        overlayClassName="z-[70]"
      >
        {/* Top chrome bar */}
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-stone-200/70 bg-stone-50/90 px-3 py-2">
          <div className="flex min-w-0 items-center gap-2">
            <div className="inline-flex min-w-0 max-w-full items-center gap-2 rounded-lg border border-stone-200/80 bg-white px-2.5 py-1 shadow-2xs">
              <ProviderIcon engine="local_cli" provider={rawProvider} size={14} />
              <DialogTitle className="truncate text-xs font-medium text-stone-800">{title}</DialogTitle>
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-0.5">
            <Tooltip content={wide ? td.narrowWidth : td.expandWidth}>
              <Button variant="ghost" size="icon-sm" aria-label={wide ? td.narrowWidth : td.expandWidth} onClick={() => setWide((v) => !v)} className="text-stone-500 hover:text-stone-800">
                {wide ? <Minimize2 className="h-3.5 w-3.5" /> : <Maximize2 className="h-3.5 w-3.5" />}
              </Button>
            </Tooltip>
            <Tooltip content={tt.verify.card.refresh}>
              <Button variant="ghost" size="icon-sm" aria-label={tt.verify.card.refresh} onClick={stream.refresh} className="text-stone-500 hover:text-stone-800">
                <RefreshCw className={`h-3.5 w-3.5 ${stream.loading ? "animate-spin" : ""}`} />
              </Button>
            </Tooltip>
            <Tooltip content={tt.common.close} shortcut="Esc">
              <Button variant="ghost" size="icon-sm" aria-label={tt.common.close} onClick={() => onOpenChange(false)} className="text-stone-500 hover:text-stone-800">
                <X className="h-4 w-4" />
              </Button>
            </Tooltip>
          </div>
        </div>
        <DialogDescription className="sr-only">{td.drawerAria}</DialogDescription>

        {/* Scrollable timeline body */}
        <div ref={scrollRef} onScroll={handleScroll} className="min-h-0 flex-1 overflow-y-auto bg-white px-5 py-4">
          {/* Centered parent context breadcrumb */}
          {parentCtx && (
            <div className="mb-4 flex items-center justify-center gap-1.5 text-xs text-stone-400">
              <Bot className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span className="truncate">{td.belongsTo(parentCtx)}</span>
            </div>
          )}

          {/* Session overview header */}
          <div className="space-y-1.5 pb-4">
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
              <span className="inline-flex items-center gap-1.5 font-medium text-stone-600">
                {isActive ? (
                  <Workflow className="h-3.5 w-3.5 text-indigo-500" aria-hidden="true" />
                ) : isFailed ? (
                  <AlertCircle className="h-3.5 w-3.5 text-rose-500" aria-hidden="true" />
                ) : isCompleted ? (
                  <CheckCircle2 className="h-3.5 w-3.5 text-emerald-600" aria-hidden="true" />
                ) : (
                  <Workflow className="h-3.5 w-3.5 text-stone-400" aria-hidden="true" />
                )}
                <span>{statusText}</span>
              </span>
              {totalTools > 0 && (
                <span className="tabular-nums text-stone-400">
                  {td.stats(totalTools, activeTools, doneTools)}
                </span>
              )}
            </div>
            <h3 className="text-base font-semibold leading-snug text-stone-900">{title}</h3>
            {promptText && (
              <div className="space-y-1">
                <p className={`whitespace-pre-wrap break-words text-sm leading-relaxed text-stone-500 ${promptExpanded ? "" : "line-clamp-3"}`}>
                  {promptText}
                </p>
                {(promptText.length > 180 || promptText.split("\n").length > 3) && (
                  <button
                    type="button"
                    onClick={() => setPromptExpanded((v) => !v)}
                    className="cursor-pointer rounded px-0.5 text-xs font-medium text-stone-400 transition hover:text-stone-700 focus-visible:ring-2 focus-visible:ring-indigo-500/40"
                  >
                    {promptExpanded ? td.collapseFull : td.showFull}
                  </button>
                )}
              </div>
            )}
          </div>

          {/* Error banner */}
          {(stream.error || stream.snapshot?.error) && (
            <div className="mb-4 rounded-xl border border-rose-200 bg-rose-50 px-3.5 py-2.5 text-xs leading-relaxed text-rose-700">
              {stream.error || stream.snapshot?.error}
            </div>
          )}

          {/* Initial skeleton */}
          {stream.loading && stream.events.length === 0 && messages.length === 0 && (
            <div className="space-y-3 py-2">
              <Skeleton className="h-12 w-full rounded-xl" />
              <Skeleton className="h-12 w-full rounded-xl" />
              <Skeleton className="h-12 w-4/5 rounded-xl" />
            </div>
          )}

          {/* Managed CLI structured timeline */}
          {!stream.loading && stream.supportsEvents && (
            <div className="space-y-5">
              {groups.length === 0 && isActive && (
                <div className="flex items-center gap-2.5 rounded-xl border border-stone-200/70 bg-stone-50/70 px-3.5 py-3 text-xs text-stone-500">
                  <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-indigo-500" aria-hidden="true" />
                  <span>{td.waitingFirstStep}</span>
                </div>
              )}

              {groups.length === 0 && !isActive && messages.length === 0 && (
                <p className="py-4 text-center text-xs text-stone-400">{td.noEventsYet}</p>
              )}

              {groups.map((group) => (
                <section key={group.turn} className="space-y-1.5">
                  <div className="flex items-center gap-2 px-1 text-xs font-medium text-stone-500">
                    <span>{groups.length > 1 ? td.turnLabel(group.turn) : td.stepsSection}</span>
                    {group.toolTotal > 0 && (
                      <span className="tabular-nums text-stone-400">
                        {group.toolDone}/{group.toolTotal}
                      </span>
                    )}
                  </div>
                  <div className="space-y-0.5">
                    {group.items.map((item) => {
                      if (item.kind === "tool") {
                        return <ToolStepRow key={item.id} step={item} />;
                      }
                      if (item.kind === "thinking") {
                        return (
                          <div key={item.id} className="py-1.5 pl-2">
                            <DetailPreviewBox title={td.thinkingLabel} content={item.text} monospace={false} />
                          </div>
                        );
                      }
                      if (item.kind === "error") {
                        return (
                          <div key={item.id} className="my-2 rounded-xl border border-rose-200 bg-rose-50 px-3.5 py-2.5 text-xs leading-relaxed text-rose-700">
                            {item.text}
                          </div>
                        );
                      }
                      if (item.kind === "steer") {
                        return (
                          <div key={item.id} className="py-1.5">
                            <DetailPreviewBox title={tt.ask.steer.inserted} content={item.text} monospace={false} />
                          </div>
                        );
                      }
                      return (
                        <div key={item.id} className="py-1.5">
                          <DetailPreviewBox title={td.assistantLabel} content={item.text} monospace={false} session={sessionId} images={imagesByTurn.get(group.turn)} running={isActive && group === groups.at(-1)} />
                        </div>
                      );
                    })}
                  </div>
                </section>
              ))}

              {/* Fallback: older completed sessions before events.jsonl existed */}
              {groups.length === 0 && messages.length > 0 && (
                <section className="space-y-2.5">
                  <div className="px-1 text-xs font-medium text-stone-500">{td.messagesSection}</div>
                  {messages.filter((m) => m.role.toLowerCase() !== "user").map((m, idx) => (
                    <DetailPreviewBox key={idx} title={td.assistantLabel} content={stripNextInput(m.text)} monospace={false} session={sessionId} images={m.images} />
                  ))}
                </section>
              )}
            </div>
          )}

          {/* External runner fallback (e.g. T3 plugin) */}
          {!stream.loading && !stream.supportsEvents && (
            <div className="space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-stone-200/80 bg-stone-50/70 px-3.5 py-2.5 text-xs text-stone-600">
                <span className="min-w-0 flex-1 leading-relaxed">{td.externalHint}</span>
                {canOpenExternal && onOpenExternal && (
                  <Button variant="secondary" size="xs" onClick={onOpenExternal}>
                    <ExternalLink className="h-3 w-3" />{tt.verify.card.openExternal}
                  </Button>
                )}
              </div>
              {messages.length > 0 ? (
                <div className="space-y-2.5">
                  {messages.map((m, idx) => (
                    <DetailPreviewBox
                      key={idx}
                      title={m.role.toLowerCase() === "user" ? td.userLabel : td.assistantLabel}
                      content={m.role.toLowerCase() === "user" ? m.text : stripNextInput(m.text)}
                      monospace={false}
                      session={sessionId}
                      images={m.images}
                    />
                  ))}
                </div>
              ) : (
                <p className="py-4 text-center text-xs text-stone-400">{td.noEventsYet}</p>
              )}
            </div>
          )}
        </div>

        {/* Pinned bottom live status + model card (isolated 1s timer) */}
        <SessionFooter
          open={open}
          isActive={isActive}
          isFailed={isFailed}
          startedAt={startedAt}
          endedAt={endedAt}
          fallbackSec={stream.snapshot?.progress?.elapsed_seconds}
          branchText={branchText}
          activeStep={activeStep}
          liveActivity={liveActivity}
          waiting={waitingStep}
          rawProvider={rawProvider}
          modelShort={modelDisplay.short}
          effortLabel={effort?.label}
        />
      </SheetContent>
    </Dialog>
  );
}
