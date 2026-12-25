import { memo, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  AlertCircle, ChevronRight, Circle, CircleCheck, CircleDot, CirclePlay, CircleSlash, Compass, FilePenLine, FileText,
  FolderOpen, GitFork, Globe, Layers, ListChecks, Loader2, Search, Sparkles,
} from "lucide-react";
import { useT } from "../../i18n";
import type { ChatThoughtRecord, ChatToolRecord } from "../../types";
import { cn } from "../../utils/cn";
import { useCopyFeedback } from "../../utils/common";
import { MarkdownBody } from "../MarkdownBody";
import { Collapsible, CopyIcon, Tooltip } from "../ui";
import {
  buildAgentTraceSteps, buildTraceSummaryText, formatWorkDuration,
  type AgentTraceStep, type PlanItemStatus, type TracePlan, type TraceVisualKind,
} from "./agentTraceHelpers";

const MAX_VISIBLE_STEPS = 18;

function TraceKindIcon({ kind, status }: { kind: TraceVisualKind; status: AgentTraceStep["status"] }) {
  if (status === "running") {
    return <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-ink-2" aria-hidden="true" />;
  }
  if (status === "error") {
    return <AlertCircle className="h-3.5 w-3.5 shrink-0 text-red" aria-hidden="true" />;
  }
  const cls = "h-3.5 w-3.5 shrink-0 text-ink-3";
  switch (kind) {
    case "thinking": return <Sparkles className={cls} aria-hidden="true" />;
    case "command": return <CirclePlay className={cls} aria-hidden="true" />;
    case "read": return <FileText className={cls} aria-hidden="true" />;
    case "folder": return <FolderOpen className={cls} aria-hidden="true" />;
    case "write": return <FilePenLine className={cls} aria-hidden="true" />;
    case "search": return <Search className={cls} aria-hidden="true" />;
    case "web": return <Globe className={cls} aria-hidden="true" />;
    case "subagent": return <GitFork className={cls} aria-hidden="true" />;
    case "plan": return <ListChecks className={cls} aria-hidden="true" />;
    default: return <Compass className={cls} aria-hidden="true" />;
  }
}

const LiveWorkingTimer = memo(function LiveWorkingTimer({
  startedAt,
  fallbackSeconds,
}: {
  startedAt?: string;
  fallbackSeconds?: number;
}) {
  const t = useT().ask.process;
  const [nowMs, setNowMs] = useState(() => Date.now());
  const mountMsRef = useRef(Date.now());

  useEffect(() => {
    setNowMs(Date.now());
    const id = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, []);

  const parsedStart = startedAt ? Date.parse(startedAt) : Number.NaN;
  const baseMs = !Number.isNaN(parsedStart) ? parsedStart : mountMsRef.current;
  const elapsed = typeof fallbackSeconds === "number" && fallbackSeconds > 0 && Number.isNaN(parsedStart)
    ? fallbackSeconds
    : Math.max(0, Math.floor((nowMs - baseMs) / 1000));

  return (
    <span role="status" className="text-xs tabular-nums text-ink-3">
      {t.workingFor(formatWorkDuration(elapsed))}
    </span>
  );
});

const PLAN_ITEM_STYLE: Record<PlanItemStatus, { icon: typeof Circle; iconCls: string; textCls: string }> = {
  done: { icon: CircleCheck, iconCls: "text-green", textCls: "text-ink-3" },
  active: { icon: CircleDot, iconCls: "text-ink", textCls: "font-medium text-ink" },
  pending: { icon: Circle, iconCls: "text-ink-3", textCls: "text-ink-2" },
  cancelled: { icon: CircleSlash, iconCls: "text-ink-3", textCls: "text-ink-3 line-through" },
};

/** The list as it was at that update, so the active step does not spin. */
function PlanChecklist({ plan }: { plan: TracePlan }) {
  const t = useT().ask.process;
  return (
    <div className="space-y-1 leading-5">
      <ol className="space-y-1">
        {plan.items.map((item, idx) => {
          const { icon: Icon, iconCls, textCls } = PLAN_ITEM_STYLE[item.status];
          return (
            <li key={idx} className="relative flex min-w-0 items-start gap-2">
              <Icon className={cn("mt-[3px] h-3.5 w-3.5 shrink-0", iconCls)} aria-hidden="true" />
              <span className="sr-only">{t.planStatus[item.status]}</span>
              <span className={cn("min-w-0 break-words", textCls)}>{item.title}</span>
            </li>
          );
        })}
      </ol>
      {plan.truncated && <p className="pl-[22px] text-ink-3">{t.planTruncated}</p>}
    </div>
  );
}

const TraceStepDetail = memo(function TraceStepDetail({ step }: { step: AgentTraceStep }) {
  const ta = useT().ask;
  const t = ta.process;
  const { copied, copy } = useCopyFeedback();

  if (step.detailKind === "thinking" && step.thoughtText) {
    return (
      <div className="ml-2 border-l border-line-strong py-1.5 pl-3.5 pr-1">
        <MarkdownBody
          markdown={step.thoughtText}
          compact
          className="text-xs leading-relaxed text-ink-2"
        />
      </div>
    );
  }

  const args = step.toolArgs ?? [];
  // A step list says it all; its bare "OK" is only worth showing when the update did not go through.
  const hideOutput = Boolean(step.plan) && (step.status === "complete" || step.status === "running");
  const output = hideOutput ? "" : step.toolOutput ?? "";
  const copySource = [
    ...args.map(([k, v]) => `${k}: ${v}`),
    output ? `${args.length > 0 ? `\n--- ${t.outputLabel} ---\n` : ""}${output}` : "",
  ].filter(Boolean).join("\n");
  const showCopy = copySource.length > 80 || copySource.includes("\n");

  return (
    <div className="ml-2 space-y-1.5 border-l border-line-strong py-1.5 pl-3.5 pr-1 text-xs">
      {step.plan && <PlanChecklist plan={step.plan} />}
      {args.length > 0 && (
        <dl className="space-y-1">
          {args.map(([label, val], idx) => (
            <div key={`${label}-${idx}`} className="grid grid-cols-[72px_minmax(0,1fr)] gap-2">
              <dt className="truncate text-ink-3">{label}</dt>
              <dd className="min-w-0 whitespace-pre-wrap break-words font-mono text-ink-2">{val}</dd>
            </div>
          ))}
        </dl>
      )}
      {output && (
        <div className="space-y-1">
          <div className="flex items-center justify-between gap-2">
            <span className="text-ink-3">{t.outputLabel}</span>
            {showCopy && (
              <Tooltip content={copied ? ta.copied : ta.copyContent}>
                <button
                  type="button"
                  onClick={() => copy(copySource)}
                  aria-label={ta.copyContent}
                  className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                >
                  <CopyIcon copied={copied} className="h-3 w-3" checkClassName="text-green" />
                  <span>{copied ? ta.copied : ta.copy}</span>
                </button>
              </Tooltip>
            )}
          </div>
          <pre
            className={cn(
              "max-h-52 overflow-y-auto whitespace-pre-wrap break-words rounded-lg bg-inset/75 px-2.5 py-2 font-mono text-xs leading-relaxed",
              step.status === "error" ? "text-red" : "text-ink-2",
            )}
          >
            {output}
          </pre>
        </div>
      )}
    </div>
  );
});

const TraceStepRow = memo(function TraceStepRow({
  step,
  open,
  onToggle,
}: {
  step: AgentTraceStep;
  open: boolean;
  onToggle: (id: string) => void;
}) {
  const isErr = step.status === "error";
  const fullLine = [step.prefix, step.primary].filter(Boolean).join(" ");
  const rightMeta = step.showClock
    ? step.clock
    : step.durationLabel || "";
  const hoverClock = !step.showClock && step.clock ? step.clock : "";

  return (
    <div className="min-w-0">
      <button
        type="button"
        disabled={!step.hasDetail}
        aria-expanded={step.hasDetail ? open : undefined}
        onClick={() => step.hasDetail && onToggle(step.id)}
        className={cn(
          "group/trace flex min-h-7 w-full min-w-0 items-center gap-2.5 rounded-control px-1.5 py-0.5 text-left text-xs leading-5 transition-colors duration-100 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
          step.hasDetail ? "cursor-pointer hover:bg-hover-2" : "cursor-default",
        )}
      >
        <TraceKindIcon kind={step.visualKind} status={step.status} />

        <span className="min-w-0 flex-1 truncate" title={fullLine}>
          {step.prefix && (
            <span className={cn(isErr ? "text-red" : step.primary ? "text-ink-2" : "text-ink-2")}>
              {step.prefix}
              {step.primary ? (step.visualKind === "read" || step.visualKind === "write" || step.visualKind === "folder" ? " " : " · ") : ""}
            </span>
          )}
          {step.primary && (
            <span
              className={cn(
                step.monoPrimary && "font-mono",
                isErr ? "text-red" : step.visualKind === "thinking" ? "text-ink-3" : "text-ink-2",
              )}
            >
              {step.primary}
            </span>
          )}
        </span>

        {(rightMeta || hoverClock || step.hasDetail) && (
          <span className="flex shrink-0 items-center gap-1.5 pl-1 tabular-nums text-ink-3">
            {rightMeta ? (
              <span>{rightMeta}</span>
            ) : hoverClock ? (
              <span className="opacity-0 transition-opacity duration-100 group-hover/trace:opacity-100">
                {hoverClock}
              </span>
            ) : null}
            {step.hasDetail && (
              <ChevronRight
                aria-hidden="true"
                className={cn(
                  "h-3.5 w-3.5 text-ink-3/70 transition-transform duration-150 group-hover/trace:text-ink-2",
                  open && "rotate-90 text-ink-2",
                )}
              />
            )}
          </span>
        )}
      </button>

      {step.hasDetail && (
        <Collapsible open={open} mountOnFirstOpen className="grid-cols-[minmax(0,1fr)]" innerClassName="min-w-0">
          <TraceStepDetail step={step} />
        </Collapsible>
      )}
    </div>
  );
});

export interface AgentProcessPanelProps {
  toolCalls: ChatToolRecord[];
  thoughts?: ChatThoughtRecord[];
  running: boolean;
  hasText: boolean;
  hasError: boolean;
  durationSeconds?: number;
  startedAt?: string;
  headerExtra?: ReactNode;
}

export function AgentProcessPanel({
  toolCalls,
  thoughts,
  running,
  hasText,
  hasError,
  durationSeconds,
  startedAt,
  headerExtra,
}: AgentProcessPanelProps) {
  const t = useT().ask.process;
  const [manualOpen, setManualOpen] = useState<boolean | null>(null);
  const [openRows, setOpenRows] = useState<Record<string, boolean>>({});
  const [showAllSteps, setShowAllSteps] = useState(false);

  const steps = useMemo(
    () => buildAgentTraceSteps(toolCalls, thoughts),
    [toolCalls, thoughts],
  );
  const hasSteps = steps.length > 0;
  if (!running && !hasSteps) return null;

  const summary = buildTraceSummaryText(steps, running, hasText);
  const hasStepError = hasError || steps.some((s) => s.status === "error");
  // Closes when the reply ends; a failed reply stays open when one of its steps holds the error.
  const expanded = manualOpen ?? (running || (hasError && steps.some((s) => s.status === "error")));

  const hiddenCount = steps.length > MAX_VISIBLE_STEPS ? steps.length - MAX_VISIBLE_STEPS : 0;
  const visibleSteps = hiddenCount > 0 && !showAllSteps
    ? steps.slice(-MAX_VISIBLE_STEPS)
    : steps;

  const showDurationBar = running || (typeof durationSeconds === "number" && durationSeconds > 0);

  const toggleRow = (id: string) => {
    setOpenRows((cur) => ({ ...cur, [id]: !(cur[id] ?? false) }));
  };

  return (
    <section className="w-full min-w-0 space-y-2 pb-1">
      {showDurationBar && (
        <div className="flex min-w-0 items-center justify-between gap-2 border-b border-line pb-2">
          {running ? (
            <LiveWorkingTimer startedAt={startedAt} fallbackSeconds={durationSeconds} />
          ) : (
            <span className="text-xs tabular-nums text-ink-3">
              {t.workedFor(formatWorkDuration(durationSeconds ?? 0))}
            </span>
          )}
          {headerExtra}
        </div>
      )}

      <div className="min-w-0">
        <button
          type="button"
          disabled={!hasSteps}
          aria-expanded={hasSteps ? expanded : undefined}
          aria-label={`${t.toggleTraceAria} · ${summary}`}
          onClick={() => hasSteps && setManualOpen(!expanded)}
          className={cn(
            "group/summary flex max-w-full min-w-0 items-center gap-2 rounded-control px-1.5 py-1 text-left text-xs transition-colors duration-100 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
            hasSteps ? "cursor-pointer hover:bg-hover-2" : "cursor-default",
          )}
        >
          {running ? (
            <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-brand" aria-hidden="true" />
          ) : hasStepError ? (
            <AlertCircle className="h-3.5 w-3.5 shrink-0 text-red" aria-hidden="true" />
          ) : (
            <Layers className="h-3.5 w-3.5 shrink-0 text-ink-3" aria-hidden="true" />
          )}

          <span className={cn("truncate font-medium tabular-nums", hasStepError && !running ? "text-red" : "text-ink-2")}>
            {summary}
          </span>

          {hasSteps && (
            <ChevronRight
              aria-hidden="true"
              className={cn(
                "h-3.5 w-3.5 shrink-0 text-ink-3/75 transition-transform duration-150 group-hover/summary:text-ink-2",
                expanded && "rotate-90",
              )}
            />
          )}
        </button>

        {hasSteps && (
          <Collapsible open={expanded} className="grid-cols-[minmax(0,1fr)]" innerClassName="min-w-0">
            <div className="mt-1 flex min-w-0 flex-col gap-0.5">
              {hiddenCount > 0 && (
                <button
                  type="button"
                  aria-expanded={showAllSteps}
                  onClick={() => setShowAllSteps((v) => !v)}
                  className="flex min-h-6 w-fit items-center rounded-control px-1.5 py-0.5 text-xs tabular-nums text-ink-3 transition-colors duration-100 hover:bg-hover-2 hover:text-ink-2 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                >
                  {showAllSteps ? t.collapseEarlierSteps(MAX_VISIBLE_STEPS) : t.showEarlierSteps(hiddenCount)}
                </button>
              )}

              {visibleSteps.map((step) => (
                <TraceStepRow
                  key={step.id}
                  step={step}
                  open={openRows[step.id] ?? step.status === "error"}
                  onToggle={toggleRow}
                />
              ))}
            </div>
          </Collapsible>
        )}
      </div>
    </section>
  );
}
