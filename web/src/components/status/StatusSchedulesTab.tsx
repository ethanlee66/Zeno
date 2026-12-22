import { CalendarClock } from "lucide-react";
import { useT } from "../../i18n";
import type { OverviewResponse, SchedulesConfig } from "../../types";
import { formatShortTime } from "../../utils/common";
import { SettingSection } from "../settings/SettingRow";
import { Button, Input, Switch } from "../ui";
import { CommandOutput, type CmdOutput } from "./CommandOutput";

export type JobKind = "reminders" | "housekeeping";

export interface StatusSchedulesTabProps {
  data: OverviewResponse;
  schedulesDraft: SchedulesConfig;
  jobRunning: JobKind | null;
  cmdOutput: CmdOutput | null;
  onChangeDraft: (updater: (prev: SchedulesConfig) => SchedulesConfig) => void;
  onRunJob: (kind: JobKind) => void;
  onClearOutput: () => void;
}

export function StatusSchedulesTab({
  data,
  schedulesDraft,
  jobRunning,
  cmdOutput,
  onChangeDraft,
  onRunJob,
  onClearOutput,
}: StatusSchedulesTabProps) {
  const ts = useT().settings.status;

  return (
    <div className="space-y-6">
      <SettingSection
        icon={<CalendarClock className="h-4 w-4" />}
        title={ts.schedulesTitle}
      >
        <div className="divide-y divide-stone-100 overflow-hidden rounded-xl border border-stone-200/90 bg-white">
          {/* Reminders row */}
          <div className={`space-y-3 px-4 py-4 transition ${schedulesDraft.reminders.enabled ? "" : "opacity-70"}`}>
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 space-y-1">
                <div className="text-sm font-medium text-stone-900">{ts.rhythm.reminders.title}</div>
                <div className="flex flex-wrap items-center gap-2 text-xs text-stone-600">
                  <span>{ts.every}</span>
                  <Input
                    size="sm"
                    type="number"
                    min={1}
                    max={10}
                    value={schedulesDraft.reminders.interval_minutes}
                    onChange={(e) =>
                      onChangeDraft((p) => ({
                        ...p,
                        reminders: {
                          ...p.reminders,
                          interval_minutes: Math.min(10, Math.max(1, Number(e.target.value) || 2)),
                        },
                      }))
                    }
                    wrapperClassName="w-20"
                    className="tabular-nums"
                  />
                  <span>{ts.minutesCheck}</span>
                </div>
              </div>
              <Switch
                checked={schedulesDraft.reminders.enabled}
                onCheckedChange={(enabled) =>
                  onChangeDraft((p) => ({ ...p, reminders: { ...p.reminders, enabled } }))
                }
                aria-label={ts.enableAria(ts.rhythm.reminders.title)}
              />
            </div>

            <div className="flex items-center justify-between gap-2 pt-1 text-xs text-stone-500">
              <span className="tabular-nums">{ts.lastRun(formatShortTime(data.event_state.last_reminders_at))}</span>
              <Button
                variant="secondary"
                size="xs"
                disabled={jobRunning !== null}
                loading={jobRunning === "reminders"}
                onClick={() => onRunJob("reminders")}
              >
                {ts.rhythm.reminders.run}
              </Button>
            </div>
          </div>

          {/* Housekeeping row */}
          <div className="space-y-3 px-4 py-4">
            <div className="space-y-1">
              <div className="text-sm font-medium text-stone-900">{ts.rhythm.housekeeping.title}</div>
              <p className="text-xs leading-relaxed text-stone-500">{ts.housekeepingDesc}</p>
            </div>
            <div className="flex items-center justify-between gap-2 pt-1 text-xs text-stone-500">
              <span className="tabular-nums">{ts.lastRun(formatShortTime(data.event_state.last_housekeeping_at))}</span>
              <Button
                variant="secondary"
                size="xs"
                disabled={jobRunning !== null}
                loading={jobRunning === "housekeeping"}
                onClick={() => onRunJob("housekeeping")}
              >
                {ts.rhythm.housekeeping.run}
              </Button>
            </div>
          </div>
        </div>

        {cmdOutput && <CommandOutput output={cmdOutput} onClose={onClearOutput} />}
      </SettingSection>
    </div>
  );
}
