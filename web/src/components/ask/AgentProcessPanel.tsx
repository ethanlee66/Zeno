import { memo, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  AlertCircle, ChevronRight, Circle, CircleCheck, CircleDot, CirclePlay, CircleSlash, Compass, FilePenLine, FileText,
  FolderOpen, GitFork, Globe, Hourglass, ListChecks, Loader2, Search, Sparkles,
} from "lucide-react";
import { useT } from "../../i18n";
import type { ChatThoughtRecord, ChatToolRecord } from "../../types";
import { cn } from "../../utils/cn";
import { useCopyFeedback } from "../../utils/common";
import { MarkdownBody } from "../MarkdownBody";
import { ExtLink } from "../sources/AuthBannerBits";
import { Collapsible, CopyIcon, Tooltip } from "../ui";
import {
  buildAgentTraceSteps, buildTraceSummaryText, currentPlanItem, formatWorkDuration, latestPlan, liveActivity, withoutPlanUpdates,
  type AgentTraceStep, type PlanItemStatus, type TracePlan, type TraceVisualKind,
} from "./agentTraceHelpers";

// Plain text rows on the page: no fills, frames or rules, only the text darkens under the pointer.
const ROW_CLS = "group/row flex min-h-7 max-w-full min-w-0 items-center gap-2 rounded-control text-left text-xs leading-5 text-ink-2 transition-colors duration-100 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none";
const OPENS_CLS = "cursor-pointer hover:text-ink";
/** Lines nested content up with its row's label: icon plus gap. */
const NEST_CLS = "pl-[22px]";

function RowChevron({ open, quiet = false }: { open: boolean; quiet?: boolean }) {
  return (
    <ChevronRight
      aria-hidden="true"
      className={cn(
        "h-3.5 w-3.5 shrink-0 text-ink-3/70 transition duration-150 group-hover/row:text-ink-2",
        open ? "rotate-90 text-ink-2" : quiet && "opacity-0 group-hover/row:opacity-100 group-focus-visible/row:opacity-100",
      )}
    />
  );
}

function TraceKindIcon({ kind, status }: { kind: TraceVisualKind; status: AgentTraceStep["status"] }) {
  if (status === "running" && kind !== "waiting") {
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
    case "waiting": return <Hourglass className={cls} aria-hidden="true" />;
    default: return <Compass className={cls} aria-hidden="true" />;
  }
}

const LiveWorkingTimer = memo(function LiveWorkingTimer({
  startedAt,
  fallbackSeconds,
  waiting,
}: {
  startedAt?: string;
  fallbackSeconds?: number;
  /** Nothing is being worked on until the owner answers. */
  waiting: boolean;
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
      {(waiting ? t.workedFor : t.workingFor)(formatWorkDuration(elapsed))}
    </span>
  );
});

const PLAN_ITEM_STYLE: Record<PlanItemStatus, { icon: typeof Circle; iconCls: string; textCls: string }> = {
  done: { icon: CircleCheck, iconCls: "text-green", textCls: "text-ink-3" },
  active: { icon: CircleDot, iconCls: "text-ink", textCls: "font-medium text-ink" },
  pending: { icon: Circle, iconCls: "text-ink-3", textCls: "text-ink-2" },
  cancelled: { icon: CircleSlash, iconCls: "text-ink-3", textCls: "text-ink-3 line-through" },
};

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
      <div className={cn(NEST_CLS, "pb-2 pr-1")}>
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
    <div className={cn(NEST_CLS, "space-y-1.5 pb-2 pr-1 text-xs")}>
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
              "max-h-52 overflow-y-auto whitespace-pre-wrap break-words font-mono text-xs leading-relaxed",
              step.status === "error" ? "text-red" : "text-ink-3",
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
        className={cn(ROW_CLS, "w-full", step.hasDetail ? OPENS_CLS : "cursor-default")}
      >
        <TraceKindIcon kind={step.visualKind} status={step.status} />

        <span className={cn("min-w-0 flex-1 truncate", isErr && "text-red")} title={fullLine}>
          {step.prefix && (
            <span>
              {step.prefix}
              {step.primary ? (step.visualKind === "read" || step.visualKind === "write" || step.visualKind === "folder" ? " " : " · ") : ""}
            </span>
          )}
          {step.primary && (
            <span
              className={cn(
                step.monoPrimary && "font-mono",
                !isErr && step.visualKind === "thinking" && "text-ink-3",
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
              <span className="opacity-0 transition-opacity duration-100 group-hover/row:opacity-100">
                {hoverClock}
              </span>
            ) : null}
            {step.hasDetail && <RowChevron open={open} quiet />}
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

/** The run's one task list, updated in place: closed it names only the current step. */
function TaskList({ plan }: { plan: TracePlan }) {
  const t = useT().ask.process;
  const [open, setOpen] = useState(false);
  const done = plan.items.filter((i) => i.status === "done").length;
  const current = currentPlanItem(plan);
  return (
    <div className="min-w-0">
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className={cn(ROW_CLS, OPENS_CLS)}>
        <ListChecks className="h-3.5 w-3.5 shrink-0 text-ink-3" aria-hidden="true" />
        <span className="shrink-0 tabular-nums">
          {t.planTitle}{plan.truncated ? "" : ` ${done}/${plan.items.length}`}
        </span>
        {current && <span className="min-w-0 truncate text-ink" title={current.title}>{current.title}</span>}
        <RowChevron open={open} />
      </button>
      <Collapsible open={open} mountOnFirstOpen className="grid-cols-[minmax(0,1fr)]" innerClassName="min-w-0">
        <div className={cn(NEST_CLS, "max-h-72 overflow-y-auto pb-1.5 pt-0.5 text-xs")}>
          <PlanChecklist plan={plan} />
        </div>
      </Collapsible>
    </div>
  );
}

/** Every step in a box of limited height; `follow` keeps the newest step in view while the run goes on. */
function StepList({ steps, nested, follow, openStepId }: { steps: AgentTraceStep[]; nested: boolean; follow: boolean; openStepId?: string }) {
  const [openRows, setOpenRows] = useState<Record<string, boolean>>({});
  const isOpen = (id: string) => openRows[id] ?? id === openStepId;
  return (
    <div
      className={cn(
        nested && NEST_CLS, "flex overflow-y-auto overscroll-contain",
        // A reversed column rests at its end, so new steps scroll in without a script.
        follow ? "flex-col-reverse" : "flex-col",
        steps.some((s) => isOpen(s.id)) ? "max-h-[min(36rem,70dvh)]" : "max-h-[min(18rem,50dvh)]",
      )}
    >
      <div className="flex min-w-0 shrink-0 flex-col">
        {steps.map((step) => (
          <TraceStepRow
            key={step.id}
            step={step}
            open={isOpen(step.id)}
            onToggle={(id) => setOpenRows((cur) => ({ ...cur, [id]: !isOpen(id) }))}
          />
        ))}
      </div>
    </div>
  );
}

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

/**
 * A run's work, kept quiet: while it runs, the task list and one line with the step in hand;
 * afterwards one line that opens to everything it did.
 */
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
  const { process: t, htmlView } = useT().ask;
  const [manualOpen, setManualOpen] = useState<{ open: boolean; follow: boolean } | null>(null);

  const { steps, plan } = useMemo(() => {
    const all = buildAgentTraceSteps(toolCalls, thoughts);
    return { steps: withoutPlanUpdates(all), plan: latestPlan(all, running) };
  }, [toolCalls, thoughts, running]);
  const hasSteps = steps.length > 0;
  const hasDuration = typeof durationSeconds === "number" && durationSeconds > 0;
  if (!running && !hasSteps && !plan) return null;

  const lastTool = steps.filter((s) => s.visualKind !== "thinking").at(-1);
  // A step that failed on the way and was worked around is no alarm; the count in the summary still tells it.
  const failedStep = hasError ? steps.filter((s) => s.status === "error").at(-1) : undefined;
  const alarm = !running && (Boolean(failedStep) || lastTool?.status === "error");
  const expanded = manualOpen?.open ?? (!running && Boolean(failedStep));
  const toggle = () => setManualOpen({ open: !expanded, follow: running });
  const stepList = hasSteps && (
    <StepList steps={steps} nested={running} follow={manualOpen?.follow ?? false} openStepId={failedStep?.id} />
  );

  if (running) {
    const live = liveActivity(steps, hasText);
    return (
      <section className="w-full min-w-0">
        <div className="flex min-h-7 min-w-0 items-center justify-between gap-2">
          <LiveWorkingTimer startedAt={startedAt} fallbackSeconds={durationSeconds} waiting={live.kind === "waiting"} />
          {headerExtra}
        </div>
        {plan && <TaskList plan={plan} />}
        <div className="flex min-w-0 items-center gap-3 text-xs">
          <button
            type="button"
            disabled={!hasSteps}
            aria-expanded={hasSteps ? expanded : undefined}
            onClick={toggle}
            className={cn(ROW_CLS, hasSteps ? OPENS_CLS : "cursor-default")}
          >
            <TraceKindIcon kind={live.kind} status="running" />
            <span className="min-w-0 truncate">
              {live.prefix}
              {live.primary && <span className={cn(live.mono && "font-mono")}>{live.prefix ? " " : ""}{live.primary}</span>}
            </span>
            {hasSteps && <RowChevron open={expanded} />}
          </button>
          {live.link && <ExtLink href={live.link} label={htmlView.open} className="text-ink-2 hover:text-ink" />}
        </div>
        <Collapsible open={expanded} mountOnFirstOpen className="grid-cols-[minmax(0,1fr)]" innerClassName="min-w-0">
          {stepList}
        </Collapsible>
      </section>
    );
  }

  const canOpen = hasSteps || Boolean(plan);
  const summary = [
    hasDuration ? t.workedFor(formatWorkDuration(durationSeconds)) : "",
    hasSteps ? buildTraceSummaryText(steps) : "",
  ].filter(Boolean).join(" · ") || t.titleDone;
  return (
    <section className="w-full min-w-0">
      <div className="flex min-w-0 items-center justify-between gap-2">
        <button
          type="button"
          disabled={!canOpen}
          aria-expanded={canOpen ? expanded : undefined}
          aria-label={canOpen ? `${t.toggleTraceAria} · ${summary}` : undefined}
          onClick={toggle}
          className={cn(ROW_CLS, "gap-1.5 text-ink-3", canOpen ? OPENS_CLS : "cursor-default")}
        >
          {alarm && <AlertCircle className="h-3.5 w-3.5 shrink-0 text-red" aria-hidden="true" />}
          <span className={cn("truncate tabular-nums", alarm && "text-red")} title={summary}>{summary}</span>
          {canOpen && <RowChevron open={expanded} />}
        </button>
        {headerExtra}
      </div>
      {canOpen && (
        <Collapsible open={expanded} mountOnFirstOpen className="grid-cols-[minmax(0,1fr)]" innerClassName="min-w-0">
          {plan && <TaskList plan={plan} />}
          {stepList}
        </Collapsible>
      )}
    </section>
  );
}
