import { MessageSquare, Pencil, Play, Trash2, type LucideIcon } from "lucide-react";
import { isSingleSpace, useDomains } from "../../domains";
import { useT } from "../../i18n";
import type { ScheduledTask } from "../../types";
import { cn } from "../../utils/cn";
import { Badge, Button, RunningSpinner, Switch, Tooltip } from "../ui";
import { repeatText, runText, wallClock, whenText } from "./scheduleText";

export function ScheduleRow({ task, now, offset, onOpenTopic, onEdit, onRun, onDelete, onEnabledChange }: {
  task: ScheduledTask;
  /** Wall clock and UTC offset of the home time zone. */
  now: string; offset: string | null;
  onOpenTopic: () => void; onEdit: () => void; onRun: () => void; onDelete: () => void; onEnabledChange: (enabled: boolean) => void;
}) {
  const domains = useDomains();
  const t = useT();
  const ts = t.schedules;
  const run = task.last_run;
  const failed = !task.running && run?.state === "failed";
  const result = !task.running && run ? runText(run, now, offset) : null;
  const meta = [
    repeatText(task.repeat, now),
    // A one-off time is the next run already.
    task.next_at && task.repeat.kind !== "once" ? ts.next(whenText(wallClock(task.next_at), now)) : null,
  ].filter(Boolean).join(" · ");

  const action = (label: string, Icon: LucideIcon, onClick: () => void, opts: { danger?: boolean; disabled?: boolean } = {}) => (
    <Tooltip content={label}>
      <Button
        variant={opts.danger ? "danger-ghost" : "ghost"} size="icon-sm" aria-label={label} disabled={opts.disabled} onClick={onClick}
        className={opts.danger ? undefined : "text-stone-400"}
      >
        <Icon className="h-3.5 w-3.5" aria-hidden="true" />
      </Button>
    </Tooltip>
  );

  return (
    <li className="relative flex flex-col gap-1.5 px-4 py-3 transition-colors hover:bg-subtle sm:flex-row sm:items-center sm:gap-4">
      <div className={cn("min-w-0 flex-1 transition-opacity", !task.enabled && !task.running && "opacity-55")}>
        <div className="flex min-w-0 items-center gap-2">
          {/* The whole row is this button; the actions lie above it. */}
          <button
            type="button" onClick={task.has_topic ? onOpenTopic : onEdit} title={task.title}
            className="min-w-0 truncate text-left text-sm font-medium text-stone-900 after:absolute after:inset-0 focus-visible:outline-none focus-visible:after:rounded-xl focus-visible:after:ring-2 focus-visible:after:ring-brand/25"
          >
            {task.title}
          </button>
          {task.domain !== "all" && !isSingleSpace(domains.list) && (
            <Badge color={domains.colorOf(task.domain)} className="px-1.5 text-2xs">{domains.shortOf(task.domain)}</Badge>
          )}
        </div>
        <div className="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-1 text-xs tabular-nums text-stone-500">
          <span>{meta}</span>
          {task.running && (
            <span className="inline-flex items-center gap-1 text-brand-ink">
              <span aria-hidden="true" className="text-stone-500">·</span>
              <RunningSpinner size="sm" label={ts.running} /><span aria-hidden="true">{ts.running}</span>
            </span>
          )}
          {result && (
            <span className={failed ? "text-rose-600" : undefined}><span aria-hidden="true" className="mr-1 text-stone-500">·</span>{result}</span>
          )}
        </div>
        {failed && run?.error && <p className="mt-0.5 truncate text-xs text-rose-600" title={run.error}>{run.error}</p>}
      </div>
      <div className="relative flex shrink-0 items-center gap-0.5 self-end sm:self-auto">
        {task.has_topic && action(ts.openTopic, MessageSquare, onOpenTopic)}
        {action(ts.runNow, Play, onRun, { disabled: task.running })}
        {action(t.common.edit, Pencil, onEdit)}
        {action(t.common.delete, Trash2, onDelete, { danger: true })}
        <Switch checked={task.enabled} onCheckedChange={onEnabledChange} aria-label={ts.enable(task.title)} className="ml-2" />
      </div>
    </li>
  );
}
