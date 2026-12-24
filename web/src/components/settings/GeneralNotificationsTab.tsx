import { useEffect, useMemo, useState } from "react";
import { Bell, Clock, FolderOpen, Monitor, MoonStar, RotateCcw, Save } from "lucide-react";
import { fetchSchedules, saveSchedules } from "../../api";
import { useT } from "../../i18n";
import type {
  OverviewResponse, QuietHoursConfig, ReminderMinLevel, SchedulesConfig,
  ZenoDesktopInfo, ZenoDesktopSettingsPatch,
} from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { CalendarAccessCard } from "../CalendarAccessCard";
import {
  Badge, Button, Input, Popover, PopoverContent, PopoverTrigger,
  SegmentedControl, Switch, TimePicker,
} from "../ui";
import { SettingRow, SettingSection } from "./SettingRow";

interface NormalizedReminders {
  enabled: boolean;
  interval_minutes: number;
  min_level: ReminderMinLevel;
  quiet_hours: QuietHoursConfig;
}

const DEFAULT_REMINDERS: NormalizedReminders = {
  enabled: true,
  interval_minutes: 2,
  min_level: "all",
  quiet_hours: { enabled: false, start: "22:00", end: "08:30" },
};

function normalizeSchedules(raw?: SchedulesConfig | null): NormalizedReminders {
  const r = raw?.reminders;
  const level = r?.min_level === "high" || r?.min_level === "overdue" ? r.min_level : "all";
  return {
    enabled: r?.enabled ?? DEFAULT_REMINDERS.enabled,
    interval_minutes: Math.max(1, Math.min(60, Number(r?.interval_minutes) || DEFAULT_REMINDERS.interval_minutes)),
    min_level: level,
    quiet_hours: {
      enabled: Boolean(r?.quiet_hours?.enabled),
      start: r?.quiet_hours?.start || DEFAULT_REMINDERS.quiet_hours.start,
      end: r?.quiet_hours?.end || DEFAULT_REMINDERS.quiet_hours.end,
    },
  };
}

function QuietTimeButton({
  label, value, onChange, disabled,
}: {
  label: string;
  value: string;
  onChange: (next: string) => void;
  disabled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="secondary"
          size="sm"
          disabled={disabled}
          className="min-w-[116px] justify-between tabular-nums"
          aria-label={label}
        >
          <span className="text-xs text-stone-500">{label}</span>
          <span className="inline-flex items-center gap-1 font-medium text-stone-900">
            <Clock className="h-3.5 w-3.5 text-stone-400" />
            {value}
          </span>
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-60 p-3">
        <TimePicker value={value} optional={false} onChange={(next) => { if (next) onChange(next); }} />
      </PopoverContent>
    </Popover>
  );
}

export interface GeneralNotificationsTabProps {
  data: OverviewResponse | null;
  desktopInfo: ZenoDesktopInfo | null;
  onPatchDesktop: (patch: ZenoDesktopSettingsPatch) => Promise<boolean>;
  onReload: () => void;
  onToast: ToastFn;
  onDirtyChange?: (dirty: boolean) => void;
}

export function GeneralNotificationsTab({
  data, desktopInfo, onPatchDesktop, onReload, onToast, onDirtyChange,
}: GeneralNotificationsTabProps) {
  const t = useT();
  const tg = t.settings.general;
  const tn = tg.notifications;
  const ts = t.settings.status;

  const initial = useMemo(
    () => normalizeSchedules(data?.schedules ?? data?.events_config?.schedules),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );
  const [saved, setSaved] = useState<NormalizedReminders>(initial);
  const [draft, setDraft] = useState<NormalizedReminders>(initial);
  const [saving, setSaving] = useState(false);

  const dirty = useMemo(() => JSON.stringify(saved) !== JSON.stringify(draft), [saved, draft]);

  useEffect(() => { onDirtyChange?.(dirty); }, [dirty, onDirtyChange]);

  useEffect(() => {
    void fetchSchedules().then((res) => {
      if (!res.schedules) return;
      const norm = normalizeSchedules(res.schedules);
      setSaved(norm);
      setDraft((cur) => (JSON.stringify(cur) === JSON.stringify(saved) ? norm : cur));
    }).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const incoming = data?.schedules ?? data?.events_config?.schedules;
    if (incoming && !dirty) {
      const norm = normalizeSchedules(incoming);
      setSaved(norm);
      setDraft(norm);
    }
  }, [data?.schedules, data?.events_config?.schedules, dirty]);

  async function handleSave() {
    setSaving(true);
    try {
      const payload: SchedulesConfig = {
        reminders: {
          enabled: draft.enabled,
          interval_minutes: Math.max(1, Math.min(60, Math.round(draft.interval_minutes) || 2)),
          min_level: draft.min_level,
          quiet_hours: { ...draft.quiet_hours },
        },
      };
      const res = await saveSchedules(payload);
      const norm = normalizeSchedules(res.schedules ?? payload);
      setSaved(norm);
      setDraft(norm);
      onToast(tn.saved);
      onReload();
    } catch (err) {
      onToast(errMsg(err, tn.saveFailed), { tone: "error" });
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="space-y-6">
      {/* Reminder & Quiet Hours (DND) */}
      <SettingSection icon={<Bell className="h-4 w-4" />} title={tn.title}>
        <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
          <SettingRow label={tn.enabledLabel} hint={tn.enabledHint}>
            <Switch
              checked={draft.enabled}
              onCheckedChange={(enabled) => setDraft((cur) => ({ ...cur, enabled }))}
            />
          </SettingRow>

          <SettingRow label={tn.intervalLabel} hint={tn.intervalHint}>
            <div className="flex items-center gap-2">
              <Input
                type="number"
                min={1}
                max={60}
                disabled={!draft.enabled}
                value={draft.interval_minutes}
                onChange={(e) => {
                  const n = Number(e.target.value);
                  if (Number.isFinite(n)) setDraft((cur) => ({ ...cur, interval_minutes: Math.max(1, Math.min(60, n)) }));
                }}
                className="w-20 text-right tabular-nums"
                aria-label={tn.intervalLabel}
              />
              <span className="text-xs text-stone-500">{tn.intervalUnit}</span>
            </div>
          </SettingRow>

          <SettingRow label={tn.minLevelLabel} hint={tn.minLevelHint}>
            <SegmentedControl<ReminderMinLevel>
              size="md"
              value={draft.min_level}
              onChange={(min_level) => setDraft((cur) => ({ ...cur, min_level }))}
              options={[
                { value: "all", label: tn.minLevels.all },
                { value: "high", label: tn.minLevels.high },
                { value: "overdue", label: tn.minLevels.overdue },
              ]}
            />
          </SettingRow>

          <div className="space-y-3 py-3.5 last:pb-0">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 flex-1 space-y-0.5">
                <div className="flex items-center gap-1.5 text-sm font-medium text-stone-900">
                  <MoonStar className="h-3.5 w-3.5 text-stone-400" aria-hidden="true" />
                  <span>{tn.quietLabel}</span>
                </div>
                <p className="text-xs leading-relaxed text-stone-500">{tn.quietHint}</p>
              </div>
              <Switch
                checked={draft.quiet_hours.enabled}
                onCheckedChange={(enabled) => setDraft((cur) => ({ ...cur, quiet_hours: { ...cur.quiet_hours, enabled } }))}
              />
            </div>

            {draft.quiet_hours.enabled && (
              <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border-subtle bg-subtle px-3 py-2.5">
                <p className="min-w-0 flex-1 text-xs text-stone-500">{tn.quietOvernightHint}</p>
                <div className="flex flex-wrap items-center gap-2">
                  <QuietTimeButton
                    label={tn.quietStart}
                    value={draft.quiet_hours.start}
                    onChange={(start) => setDraft((cur) => ({ ...cur, quiet_hours: { ...cur.quiet_hours, start } }))}
                  />
                  <span className="text-xs text-stone-400" aria-hidden="true">–</span>
                  <QuietTimeButton
                    label={tn.quietEnd}
                    value={draft.quiet_hours.end}
                    onChange={(end) => setDraft((cur) => ({ ...cur, quiet_hours: { ...cur.quiet_hours, end } }))}
                  />
                </div>
              </div>
            )}
          </div>

          {dirty && (
            <div className="flex items-center justify-end gap-2 pt-3.5">
              <Button variant="ghost" size="sm" disabled={saving} onClick={() => setDraft(saved)}>
                <RotateCcw className="h-3.5 w-3.5" />
                {tn.revert}
              </Button>
              <Button variant="primary" size="sm" loading={saving} onClick={() => void handleSave()}>
                <Save className="h-3.5 w-3.5" />
                {saving ? tn.saving : tn.save}
              </Button>
            </div>
          )}
        </div>
      </SettingSection>

      {/* Desktop & Tray Behavior */}
      <SettingSection icon={<Monitor className="h-4 w-4" />} title={tg.desktopTitle}>
        {desktopInfo ? (
          <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2 pb-3.5">
              <div className="flex items-center gap-2">
                <span className="text-sm font-medium text-stone-900">{ts.desktopTitle}</span>
                <Badge tone="success" className="rounded-full px-2">{ts.desktopManaged}</Badge>
              </div>
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  void window.zenoDesktop?.testNotification();
                  onToast(tg.testNotificationSent);
                }}
              >
                <Bell className="h-3.5 w-3.5" />
                {ts.testNotification}
              </Button>
            </div>

            <SettingRow label={tn.closeToTray} hint={tn.closeToTrayHint}>
              <Switch
                checked={desktopInfo.closeToTray}
                onCheckedChange={(closeToTray) => void onPatchDesktop({ closeToTray })}
              />
            </SettingRow>

            <SettingRow label={ts.launchAtLogin} hint={tn.launchAtLoginHint}>
              <Switch
                checked={desktopInfo.launchAtLogin}
                onCheckedChange={(launchAtLogin) => void onPatchDesktop({ launchAtLogin })}
              />
            </SettingRow>

            <SettingRow label={ts.releaseOnHide} hint={tn.releaseOnHideHint}>
              <Switch
                checked={desktopInfo.releaseWindowOnHide}
                onCheckedChange={(releaseWindowOnHide) => void onPatchDesktop({ releaseWindowOnHide })}
              />
            </SettingRow>

            {desktopInfo.zenoRoot && (
              <div className="flex flex-wrap items-center justify-between gap-3 pt-3.5">
                <div className="min-w-0 flex-1 space-y-0.5">
                  <div className="text-sm font-medium text-stone-900">{ts.dataFolder}</div>
                  <p className="truncate font-mono text-xs text-stone-500" title={desktopInfo.zenoRoot}>{desktopInfo.zenoRoot}</p>
                  <p className="text-xs text-stone-400">{ts.dataFolderHint}</p>
                </div>
                <Button variant="secondary" size="sm" onClick={() => void window.zenoDesktop?.openPath("workspace")}>
                  <FolderOpen className="h-3.5 w-3.5" />
                  {ts.dataFolder}
                </Button>
              </div>
            )}
          </div>
        ) : (
          <div className="rounded-xl border border-border-default bg-subtle px-4 py-3 text-xs text-stone-500">
            {tn.desktopOnlyHint}
          </div>
        )}

        <CalendarAccessCard onToast={onToast} />
      </SettingSection>
    </div>
  );
}
