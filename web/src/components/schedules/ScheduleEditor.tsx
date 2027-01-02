import { useState, type FormEvent, type KeyboardEvent, type ReactNode } from "react";
import { CalendarClock, Clock } from "lucide-react";
import { isSingleSpace, useDomains } from "../../domains";
import { useT } from "../../i18n";
import type { ChatEngines, DomainScope, ScheduledTask, ScheduledTaskPayload } from "../../types";
import { cn } from "../../utils/cn";
import { errMsg } from "../../utils/common";
import { isMacPlatform, isPrimaryMod } from "../../utils/shortcuts";
import { EnginePicker } from "../ask/EnginePicker";
import { resolveEnginePref } from "../ask/enginePref";
import { FieldError } from "../FormBits";
import {
  Button, Calendar, Dialog, DialogContent, DialogDescription, DialogTitle, Input, Popover, PopoverContent, PopoverTrigger, SegmentedControl, Select,
  Textarea, TimePicker, Tooltip,
} from "../ui";
import {
  formOf, issueOf, newForm, payloadOf, repeatOf, WORKDAYS, type IntervalUnit, type RepeatKind, type ScheduleForm, type SchedulePreset,
} from "./scheduleForm";
import { dateText, repeatText } from "./scheduleText";

const KINDS: RepeatKind[] = ["daily", "weekly", "monthly", "interval", "once"];
const UNITS: IntervalUnit[] = ["minutes", "hours"];
const DAYS_OF_MONTH = Array.from({ length: 31 }, (_, i) => String(i + 1));

const Chip = ({ on, label, children, onClick }: { on: boolean; label?: string; children: ReactNode; onClick: () => void }) => (
  <button
    type="button" aria-pressed={on} aria-label={label} onClick={onClick}
    className={cn(
      "inline-flex h-7 min-w-7 items-center justify-center rounded-lg border px-1.5 text-xs font-medium transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25",
      on ? "border-brand-border bg-brand-tint text-brand-ink" : "border-border-default bg-white text-stone-600 hover:border-border-strong hover:text-stone-900",
    )}
  >
    {children}
  </button>
);

const Field = ({ label, children }: { label: string; children: ReactNode }) => (
  <>
    <span className="text-xs font-medium text-stone-500 max-sm:mt-1.5">{label}</span>
    <div className="flex min-w-0 flex-wrap items-center gap-1.5">{children}</div>
  </>
);

/** Creates a task, or edits `task`. Mounted per use, so its fields start from what was opened. */
export function ScheduleEditor({ task, preset, now, engines, onOpenEngines, onSave, onClose }: {
  task: ScheduledTask | null; preset?: SchedulePreset;
  /** Wall clock of the home time zone. */
  now: string;
  engines: ChatEngines | null; onOpenEngines: () => void;
  onSave: (payload: ScheduledTaskPayload) => Promise<void>; onClose: () => void;
}) {
  const domains = useDomains();
  const t = useT();
  const ts = t.schedules, tf = ts.form;
  const [form, setForm] = useState<ScheduleForm>(() => (task ? formOf(task, now) : newForm(now, preset)));
  const [tried, setTried] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const set = (patch: Partial<ScheduleForm>) => { setForm((cur) => ({ ...cur, ...patch })); setError(""); };

  const issue = issueOf(form, now, task);
  const noPrompt = !form.prompt.trim();
  // Another choice made before the topic began can still be taken back.
  const workspaceFixed = task !== null && (task.has_topic || task.running) && form.domain === task.domain;
  const title = task ? ts.editTitle : ts.createTitle;
  const isWorkdays = form.days.length === WORKDAYS.length && WORKDAYS.every((d) => form.days.includes(d));

  async function submit(e?: FormEvent) {
    e?.preventDefault();
    setTried(true);
    if (saving || noPrompt || issue) return;
    setSaving(true);
    try {
      await onSave(payloadOf(form, now, task));
      onClose();
    } catch (err) {
      setError(errMsg(err, ts.saveFailed));
      setSaving(false);
    }
  }
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key !== "Enter" || !isPrimaryMod(e.nativeEvent)) return;
    e.preventDefault();
    void submit();
  };

  const timeButton = (
    <Popover>
      <PopoverTrigger asChild>
        <Button aria-label={`${tf.time} ${form.time}`} className="tabular-nums"><Clock className="h-3.5 w-3.5 text-stone-400" />{form.time}</Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-60"><TimePicker value={form.time} onChange={(time) => set({ time })} optional={false} /></PopoverContent>
    </Popover>
  );

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[calc(100dvh-2rem)] max-w-lg overflow-y-auto" aria-label={title}>
        <form onSubmit={submit} onKeyDown={onKeyDown} className="p-5">
          <DialogTitle className="text-base font-semibold text-stone-900">{title}</DialogTitle>
          <DialogDescription className="sr-only">{title}</DialogDescription>
          <Textarea
            autoFocus rows={4} value={form.prompt} onChange={(e) => set({ prompt: e.target.value })} placeholder={tf.prompt} aria-label={tf.prompt}
            error={tried && noPrompt} className="mt-4 block max-h-64 min-h-24 resize-y"
          />
          <FieldError message={tried && noPrompt ? ts.issue.prompt : null} className="mt-1" />

          <div className="mt-4 grid items-center gap-x-3 gap-y-1.5 sm:grid-cols-[4rem_1fr] sm:gap-y-2.5">
            <Field label={tf.repeat}>
              <SegmentedControl options={KINDS.map((kind) => ({ value: kind, label: tf.kinds[kind] }))} value={form.kind} onChange={(kind) => set({ kind })} />
            </Field>
            <Field label={tf.time}>
              {form.kind === "weekly" && (
                <>
                  {tf.weekdays.map((name, i) => {
                    const day = i + 1, on = form.days.includes(day);
                    return <Chip key={day} on={on} label={tf.weekdayAria(day)} onClick={() => set({ days: on ? form.days.filter((d) => d !== day) : [...form.days, day] })}>{name}</Chip>;
                  })}
                  <Chip on={isWorkdays} onClick={() => set({ days: WORKDAYS })}>{tf.workdays}</Chip>
                </>
              )}
              {form.kind === "monthly" && (
                <Select
                  value={String(form.day)} onValueChange={(day) => set({ day: Number(day) })} aria-label={tf.dayOfMonth}
                  options={DAYS_OF_MONTH.map((d) => ({ value: d, label: tf.dayOption(Number(d)) }))}
                />
              )}
              {form.kind === "interval" && (
                <>
                  <Input
                    size="sm" inputMode="numeric" value={form.every} maxLength={5} aria-label={tf.interval} error={issue === "interval"}
                    onChange={(e) => set({ every: e.target.value.replace(/\D/g, "") })} className="h-7 w-16 tabular-nums"
                  />
                  <SegmentedControl options={UNITS.map((unit) => ({ value: unit, label: tf.units[unit] }))} value={form.unit} onChange={(unit) => set({ unit })} />
                </>
              )}
              {form.kind === "once" && (
                <Popover>
                  <PopoverTrigger asChild>
                    <Button className="tabular-nums"><CalendarClock className="h-3.5 w-3.5 text-stone-400" />{dateText(`${form.date}T${form.time}`, now)}</Button>
                  </PopoverTrigger>
                  <PopoverContent align="start" className="w-[272px] space-y-3">
                    <Calendar value={form.date} onChange={(date) => set({ date })} showPresets={false} />
                    <TimePicker value={form.time} onChange={(time) => set({ time })} optional={false} />
                  </PopoverContent>
                </Popover>
              )}
              {form.kind !== "interval" && form.kind !== "once" && timeButton}
            </Field>
            <Field label={tf.name}>
              <Input size="sm" value={form.title} onChange={(e) => set({ title: e.target.value })} placeholder={tf.optional} aria-label={tf.name} />
            </Field>
            {!isSingleSpace(domains.list) && (
              <Field label={tf.workspace}>
                <Select<DomainScope>
                  value={form.domain} onValueChange={(domain) => set({ domain })} disabled={workspaceFixed} aria-label={tf.workspace}
                  options={[{ value: "all", label: t.common.all }, ...domains.list.map((d) => ({ value: d.id, label: d.label, dotColor: d.color }))]}
                />
              </Field>
            )}
            {engines?.default && (
              <Field label={tf.model}>
                <div className="-ml-2">
                  <EnginePicker
                    engines={engines} value={resolveEnginePref(form.engine, engines) ?? null} onChange={(engine) => set({ engine })}
                    onOpen={onOpenEngines} hidePermission
                  />
                </div>
              </Field>
            )}
          </div>

          <div className="mt-5 flex flex-wrap items-center justify-end gap-2">
            <div aria-live="polite" className="mr-auto min-w-0 text-xs">
              {error || issue
                ? <FieldError message={error || (issue && ts.issue[issue])} />
                : <span className="tabular-nums text-stone-500">{repeatText(repeatOf(form), now)}</span>}
            </div>
            <Button size="md" onClick={onClose}>{t.common.cancel}</Button>
            <Tooltip content={t.common.save} shortcut={isMacPlatform(window.zenoDesktop?.platform) ? "⌘↵" : "Ctrl+↵"}>
              <Button type="submit" variant="primary" size="md" loading={saving}>{t.common.save}</Button>
            </Tooltip>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
