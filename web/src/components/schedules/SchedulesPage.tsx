import { useState } from "react";
import { Plus } from "lucide-react";
import { useT } from "../../i18n";
import type { ChatEngines, ScheduledTask } from "../../types";
import type { ToastFn } from "../../utils/toast";
import { Button, Skeleton, useConfirm } from "../ui";
import { ScheduleEditor } from "./ScheduleEditor";
import type { SchedulePreset } from "./scheduleForm";
import { ScheduleRow } from "./ScheduleRow";
import { useScheduledTasks } from "./useScheduledTasks";

const EXAMPLES: Array<{ id: "unread" | "week" | "stale"; preset: SchedulePreset }> = [
  { id: "unread", preset: { kind: "daily", time: "09:00" } },
  { id: "week", preset: { kind: "weekly", days: [5], time: "17:00" } },
  { id: "stale", preset: { kind: "monthly", day: 1, time: "09:00" } },
];

export interface SchedulesPageProps {
  engines: ChatEngines | null; onOpenEngines: () => void;
  onOpenTopic: (sessionId: string) => void;
  /** A run began or ended: the topic list is out of date. */
  onRunsChanged: () => void;
  onToast: ToastFn;
}

export function SchedulesPage({ engines, onOpenEngines, onOpenTopic, onRunsChanged, onToast }: SchedulesPageProps) {
  const t = useT();
  const ts = t.schedules;
  const { tasks, error, now, offset, reload, setEnabled, run, save, remove } = useScheduledTasks({ onRunsChanged, onToast });
  const { confirm, dialog } = useConfirm();
  const [editor, setEditor] = useState<{ task: ScheduledTask | null; preset?: SchedulePreset } | null>(null);

  // As it is now: it may have run since the editor was opened.
  const edited = editor?.task ? tasks?.find((task) => task.id === editor.task?.id) ?? editor.task : null;

  const createButton = <Button variant="primary" size="sm" onClick={() => setEditor({ task: null })}><Plus className="h-3.5 w-3.5" />{ts.create}</Button>;

  async function askDelete(task: ScheduledTask) {
    const ok = await confirm({
      title: ts.deleteTitle(task.title), description: task.has_topic ? ts.deleteKeepsTopic : undefined, confirmText: t.common.delete, tone: "danger",
    });
    if (ok) await remove(task);
  }

  return (
    <div className="h-full min-h-0 w-full flex-1 overflow-y-auto bg-white">
      <div className="mx-auto max-w-3xl px-4 pt-3.5 pb-10 sm:px-6 lg:pt-6">
        <div className="mb-4 flex h-7 items-center justify-between gap-2">
          <h1 className="truncate text-base font-semibold tracking-tight text-stone-900 max-lg:sr-only">{t.shell.views.schedules}</h1>
          {Boolean(tasks?.length) && <div className="ml-auto">{createButton}</div>}
        </div>

        {tasks === null && !error && <div className="space-y-2">{[0, 1, 2].map((i) => <Skeleton key={i} className="h-[62px] rounded-xl" />)}</div>}
        {tasks === null && error && (
          <div role="alert" className="flex flex-col items-center gap-3 px-6 py-16 text-center text-sm text-rose-600">
            <span>{error}</span>
            <Button size="sm" onClick={() => void reload()}>{t.common.retry}</Button>
          </div>
        )}
        {tasks?.length === 0 && (
          <div className="flex flex-col items-center gap-4 px-2 py-16 text-center">
            <p className="text-sm text-stone-500">{ts.empty}</p>
            {createButton}
            <div className="mt-2 flex flex-wrap justify-center gap-2">
              {EXAMPLES.map(({ id, preset }) => (
                <button
                  key={id} type="button" onClick={() => setEditor({ task: null, preset: { ...preset, prompt: ts.examples[id].prompt } })}
                  className="rounded-full border border-border-default bg-white px-3 py-1.5 text-xs text-stone-600 transition hover:border-border-strong hover:bg-subtle hover:text-stone-900 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25"
                >
                  {ts.examples[id].label}
                </button>
              ))}
            </div>
          </div>
        )}
        {tasks && tasks.length > 0 && (
          <ul className="divide-y divide-border-subtle overflow-hidden rounded-xl border border-border-default bg-white">
            {tasks.map((task) => (
              <ScheduleRow
                key={task.id} task={task} now={now} offset={offset}
                onOpenTopic={() => onOpenTopic(task.session_id)} onEdit={() => setEditor({ task })} onRun={() => void run(task)}
                onDelete={() => void askDelete(task)} onEnabledChange={(enabled) => void setEnabled(task, enabled)}
              />
            ))}
          </ul>
        )}
      </div>
      {editor && (
        <ScheduleEditor
          task={edited} preset={editor.preset} now={now} engines={engines} onOpenEngines={onOpenEngines}
          onSave={save} onClose={() => setEditor(null)}
        />
      )}
      {dialog}
    </div>
  );
}
