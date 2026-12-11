import { useEffect, useMemo, useState } from "react";
import {
  Activity, Bell, CalendarClock, FolderOpen, Mail, Monitor, Play,
  RefreshCw, RotateCcw, Search, Sparkles, Terminal, X,
} from "lucide-react";
import { fetchSchedules, runAiTriage, runCatchup, runRhythm, saveSchedules } from "../api";
import { useDomains } from "../domains";
import { tr, useT } from "../i18n";
import type { DomainId, ZenoDesktopInfo, MailAccountStatus, OverviewResponse, SchedulesConfig } from "../types";
import { errMsg, formatShortTime, useCopyFeedback } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { CalendarAccessCard } from "./CalendarAccessCard";
import { CodingLoopMetricsCard } from "./CodingLoopMetricsCard";
import { StatusDot } from "./FormBits";
import { HealthBanner } from "./HealthBanner";
import type { SettingsSection } from "./SettingsModal";
import { Badge, Button, CopyIcon, Input, SegmentedControl, Select, Switch, Tooltip, type BadgeTone } from "./ui";

type StatusTab = "overview" | "schedules" | "system";
type LogChannel = "all" | "event" | "feishu";
type RhythmKind = "reminders" | "morning-brief" | "evening-wrapup" | "weekly-review";

const DEFAULT_SCHEDULES: SchedulesConfig = {
  reminders: { enabled: true, interval_minutes: 2 },
  morning_brief: { enabled: true, time: "08:30", days: [1, 2, 3, 4, 5, 6, 7] },
  evening_wrapup: { enabled: true, time: "22:30", days: [1, 2, 3, 4, 5, 6, 7] },
  weekly_review: { enabled: true, time: "20:00", days: [7] },
};

const sm = () => tr().settings.status;
const weekdayOptions = () => sm().weekdays.map((label, i) => ({ value: String(i + 1), label }));

// Text fields are getters so they follow the active locale.
const rhythm = (key: keyof SchedulesConfig, kind: RhythmKind, lastField: keyof OverviewResponse["event_state"], placeholder?: string) => ({
  key, kind, lastField, placeholder,
  get title() { return sm().rhythm[key].title; },
  get runLabel() { return sm().rhythm[key].run; },
  get doneLabel() { return sm().rhythm[key].done; },
});
const RHYTHM_META = [
  rhythm("reminders", "reminders", "last_reminders_at"),
  rhythm("morning_brief", "morning-brief", "last_morning_brief_at", "08:30"),
  rhythm("evening_wrapup", "evening-wrapup", "last_evening_wrapup_at", "22:30"),
  rhythm("weekly_review", "weekly-review", "last_weekly_review_at", "20:00"),
];

const cloneSchedules = (s: SchedulesConfig): SchedulesConfig => ({
  reminders: { ...s.reminders },
  morning_brief: { ...s.morning_brief, days: [...s.morning_brief.days] },
  evening_wrapup: { ...s.evening_wrapup, days: [...s.evening_wrapup.days] },
  weekly_review: { ...s.weekly_review, days: [...s.weekly_review.days] },
});

export interface StatusPanelProps {
  data: OverviewResponse | null;
  desktopInfo: ZenoDesktopInfo | null;
  syncing: boolean;
  onSync: () => Promise<void>;
  onReload: () => Promise<void>;
  onPatchDesktop: (patch: { launchAtLogin?: boolean; releaseWindowOnHide?: boolean }) => void;
  onOpenSection: (section: SettingsSection) => void;
  onToast: ToastFn;
  onDirtyChange?: (dirty: boolean) => void;
  onBusyChange?: (busy: boolean) => void;
}

function mailStatusMeta(st: MailAccountStatus): { tone: BadgeTone; text: string; healthy: boolean } {
  const a = st.api_status ?? "", m = tr().settings.status.mail;
  if (!a) return { tone: "neutral", text: m.never, healthy: false };
  if (a === "ok") return { tone: st.warnings?.length ? "warn" : "success", text: st.new_count ? m.okNew(st.new_count) : m.ok, healthy: true };
  if (a === "partial") return { tone: "warn", text: m.partial, healthy: false };
  if (a === "auth_failed") return { tone: "danger", text: m.authFailed, healthy: false };
  if (a === "credential_missing") return { tone: "warn", text: m.credMissing, healthy: false };
  return { tone: "danger", text: st.stale ? m.failedStale : m.failed, healthy: false };
}

function mailDisplayName(raw: string, fallbackId: string): string {
  const m = raw.match(/^(?:邮件|Mail)\((.+)\)$/); // i18n-ignore: backend collector label format
  return (m ? m[1] : raw).trim() || fallbackId;
}

export function StatusPanel({
  data, desktopInfo, syncing, onSync, onReload, onPatchDesktop, onOpenSection, onToast, onDirtyChange, onBusyChange,
}: StatusPanelProps) {
  const domains = useDomains();
  const ts = useT().settings.status;
  const [tab, setTab] = useState<StatusTab>("overview");
  const [showDisabledStreams, setShowDisabledStreams] = useState(false);

  const [triaging, setTriaging] = useState(false);
  const [catchupRunning, setCatchupRunning] = useState(false);
  const [rhythmRunning, setRhythmRunning] = useState<RhythmKind | null>(null);
  const [cmdOutput, setCmdOutput] = useState<{ title: string; text: string } | null>(null);

  const [savedSchedules, setSavedSchedules] = useState<SchedulesConfig>(() => cloneSchedules(data?.schedules ?? data?.events_config?.schedules ?? DEFAULT_SCHEDULES));
  const [schedulesDraft, setSchedulesDraft] = useState<SchedulesConfig>(() => cloneSchedules(data?.schedules ?? data?.events_config?.schedules ?? DEFAULT_SCHEDULES));
  const [savingSchedules, setSavingSchedules] = useState(false);

  const [logChannel, setLogChannel] = useState<LogChannel>("all");
  const [logQuery, setLogQuery] = useState("");
  const copyLogs = useCopyFeedback(1500);
  const copyOutput = useCopyFeedback(1500);

  const schedulesDirty = useMemo(
    () => JSON.stringify(savedSchedules) !== JSON.stringify(schedulesDraft),
    [savedSchedules, schedulesDraft],
  );

  useEffect(() => { onDirtyChange?.(schedulesDirty); }, [schedulesDirty, onDirtyChange]);
  useEffect(() => { onBusyChange?.(catchupRunning || triaging); }, [catchupRunning, triaging, onBusyChange]);

  useEffect(() => {
    void fetchSchedules().then((res) => {
      if (res.schedules) {
        const norm = cloneSchedules(res.schedules);
        setSavedSchedules(norm);
        setSchedulesDraft((cur) => (JSON.stringify(cur) === JSON.stringify(savedSchedules) ? norm : cur));
      }
    }).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const incoming = data?.schedules ?? data?.events_config?.schedules;
    if (incoming && !schedulesDirty) {
      const norm = cloneSchedules(incoming);
      setSavedSchedules(norm);
      setSchedulesDraft(norm);
    }
  }, [data?.schedules, data?.events_config?.schedules, schedulesDirty]);

  async function handleAiTriage(force: boolean, dryRun: boolean) {
    setTriaging(true);
    try {
      const res = await runAiTriage(force, dryRun);
      if (res.stdout || res.stderr) {
        setCmdOutput({ title: dryRun ? ts.prescreenDryOutput : ts.triageOutput, text: res.stdout || res.stderr || "" });
      }
      if (res.ok) {
        onToast(
          dryRun
            ? ts.prescreenDryDone
            : res.busy
              ? ts.triageBusy
              : res.async
                ? ts.triageStarted(res.provider ?? "local_cli")
                : ts.triageTriggered,
        );
        await onReload();
      } else {
        onToast(res.error || res.stderr || ts.triageFailed);
      }
    } catch (err) {
      onToast(errMsg(err, ts.triageError));
    } finally {
      setTriaging(false);
    }
  }

  async function handleCatchup(dryRun: boolean) {
    setCatchupRunning(true);
    try {
      const res = await runCatchup(dryRun);
      setCmdOutput({ title: dryRun ? ts.catchupDryOutput : ts.catchupOutput, text: res.stdout || res.stderr || (res.ok ? ts.done : ts.runFailed) });
      await onReload();
    } catch (err) {
      onToast(errMsg(err, ts.catchupError));
    } finally {
      setCatchupRunning(false);
    }
  }

  async function handleRunRhythm(kind: RhythmKind) {
    setRhythmRunning(kind);
    const meta = RHYTHM_META.find((r) => r.kind === kind);
    try {
      const res = await runRhythm(kind);
      if (res.stdout || res.stderr) {
        setCmdOutput({ title: ts.rhythmOutput(meta?.title ?? kind), text: res.stdout || res.stderr || "" });
      }
      if (res.ok) {
        onToast(res.busy ? ts.backgroundBusy : meta?.doneLabel ?? ts.done);
        await onReload();
      } else {
        onToast(res.error || res.stderr || ts.rhythmFailed);
      }
    } catch (err) {
      onToast(errMsg(err, ts.rhythmError));
    } finally {
      setRhythmRunning(null);
    }
  }

  async function handleSaveSchedules() {
    setSavingSchedules(true);
    try {
      const res = await saveSchedules(schedulesDraft);
      if (res.ok) {
        const norm = cloneSchedules(res.schedules);
        setSavedSchedules(norm);
        setSchedulesDraft(norm);
        onToast(ts.schedulesSaved);
        await onReload();
      } else {
        onToast(res.error || ts.schedulesSaveFailed);
      }
    } catch (err) {
      onToast(errMsg(err, ts.schedulesSaveFailed));
    } finally {
      setSavingSchedules(false);
    }
  }

  const streams = data?.events_config.feishu_streams ?? [];
  const enabledStreams = useMemo(() => streams.filter((s) => s.enabled), [streams]);
  const disabledStreams = useMemo(() => streams.filter((s) => !s.enabled), [streams]);

  const mailAccounts = useMemo(() => {
    const chDomains = data?.channels?.domains ?? {};
    const out: Array<{ domainId: DomainId; accountId: string; status: MailAccountStatus }> = [];
    const orderedIds = [
      ...domains.list.map((d) => d.id).filter((id) => Boolean(chDomains[id]?.mail)),
      ...Object.keys(chDomains).filter((id) => Boolean(chDomains[id]?.mail) && !domains.list.some((d) => d.id === id)),
    ];
    for (const domainId of orderedIds) {
      const mailMap = chDomains[domainId]?.mail ?? {};
      for (const [accountId, st] of Object.entries(mailMap)) {
        if (st && typeof st === "object") out.push({ domainId, accountId, status: st });
      }
    }
    return out;
  }, [data?.channels?.domains, domains.list]);
  const healthyMailCount = useMemo(() => mailAccounts.filter((m) => mailStatusMeta(m.status).healthy).length, [mailAccounts]);

  const eventLogs = data?.event_log ?? [];
  const feishuLogs = data?.feishu_stream_log ?? [];
  const allLogLines = useMemo(() => {
    if (logChannel === "event") return eventLogs;
    if (logChannel === "feishu") return feishuLogs;
    return [...feishuLogs, ...eventLogs];
  }, [logChannel, eventLogs, feishuLogs]);

  const filteredLogLines = useMemo(() => {
    const q = logQuery.trim().toLowerCase();
    const list = q ? allLogLines.filter((l) => l.toLowerCase().includes(q)) : allLogLines;
    return list.slice(-80);
  }, [allLogLines, logQuery]);

  if (!data) return null;

  const runningDaemons = data.daemons.filter((d) => d.running || d.loaded).length;
  const enabledRhythms = RHYTHM_META.filter((item) => schedulesDraft[item.key].enabled).length;
  const totalLogsCount = eventLogs.length + feishuLogs.length;

  return (
    <div className="space-y-4">
      {/* Lightweight Top Bar */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <SegmentedControl
          size="md"
          value={tab}
          onChange={setTab}
          options={[
            {
              value: "overview",
              label: ts.tabOverview,
              count: `${runningDaemons}/${data.daemons.length}`,
            },
            {
              value: "schedules",
              label: (
                <span className="inline-flex items-center gap-1.5">
                  {ts.tabSchedules}
                  {schedulesDirty && <span className="h-1.5 w-1.5 rounded-full bg-amber-500" aria-label={ts.unsavedChanges} />}
                </span>
              ),
              count: `${enabledRhythms}/${RHYTHM_META.length}`,
            },
            {
              value: "system",
              label: ts.tabSystem,
              count: totalLogsCount > 0 ? totalLogsCount : undefined,
            },
          ]}
        />

        <div className="flex flex-wrap items-center gap-1.5">
          {tab === "overview" && (
            <>
              <Button variant="secondary" size="sm" disabled={syncing} onClick={() => void onSync()}>
                <RefreshCw className={`h-3.5 w-3.5 ${syncing ? "animate-spin" : ""}`} />
                {syncing ? ts.syncing : ts.syncNow}
              </Button>
              <Button variant="secondary" size="sm" disabled={triaging} onClick={() => void handleAiTriage(true, false)}>
                <Sparkles className={`h-3.5 w-3.5 text-indigo-500 ${triaging ? "animate-pulse" : ""}`} />
                {triaging ? ts.triaging : ts.forceTriage}
              </Button>
            </>
          )}
          {tab === "schedules" && (
            <span className="text-xs text-stone-400">{ts.lastSync(formatShortTime(data.sync_status.last_sync_at))}</span>
          )}
          {tab === "system" && desktopInfo && (
            <Button variant="secondary" size="sm" onClick={() => void window.zenoDesktop?.openPath("logs")}>
              <FolderOpen className="h-3.5 w-3.5" />{ts.openLogs}
            </Button>
          )}
        </div>
      </div>

      {/* Health alerts stay visible across tabs when present */}
      <HealthBanner health={data.health} className="mb-0" />

      {/* TAB 1: Live Operations Overview */}
      {tab === "overview" && (
        <div className="space-y-4">
          {/* Compact 4-column Daemon Status Strip */}
          <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
            <div className="grid grid-cols-2 divide-y divide-stone-100 lg:grid-cols-4 lg:divide-x lg:divide-y-0">
              {data.daemons.map((d) => (
                <div key={d.key} className="px-3.5 py-2.5">
                  <div className="flex items-center justify-between gap-2">
                    <span className="truncate text-xs font-semibold text-stone-900">{d.title}</span>
                    <StatusDot ok={d.running || d.loaded} />
                  </div>
                  <p className="mt-1 truncate font-mono text-2xs text-stone-500">
                    {d.running ? ts.daemonRunning(d.pid) : d.loaded ? ts.daemonLoaded : ts.daemonUnloaded}
                  </p>
                </div>
              ))}
            </div>
          </section>

          {/* Prescreen & Catchup Card — each task paired directly with its own actions */}
          <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <h3 className="text-sm font-semibold text-stone-900">{ts.tasksTitle}</h3>
                <span className="text-xs text-stone-400">{ts.lastSync(formatShortTime(data.sync_status.last_sync_at))}</span>
              </div>
              {data.brain && (
                <Tooltip content={ts.goBrain}>
                  <button
                    type="button"
                    onClick={() => onOpenSection("brain")}
                    className="inline-flex cursor-pointer items-center gap-1.5 rounded-full bg-stone-100 px-2.5 py-0.5 font-mono text-xs font-medium leading-4 text-stone-700 transition hover:bg-stone-200"
                  >
                    <StatusDot ok={data.brain.ready} warn={data.brain.running?.running} />
                    {data.brain.running?.running ? ts.brainRunning(data.brain.label) : data.brain.label}
                  </button>
                </Tooltip>
              )}
            </div>

            <div className="divide-y divide-stone-100 overflow-hidden rounded-lg border border-stone-200/80">
              <div className="flex flex-wrap items-center justify-between gap-2 bg-stone-50/40 px-3 py-2.5">
                <div className="min-w-0">
                  <div className="text-xs font-medium text-stone-800">
                    {ts.prescreenTitle(mailAccounts.length > 0)}
                  </div>
                  <div className="mt-0.5 font-mono text-2xs text-stone-500">
                    {ts.last(formatShortTime(data.event_state.last_prescreen_at), data.event_state.last_prescreen_result || ts.pending)}
                  </div>
                </div>
                <Button variant="secondary" size="xs" disabled={triaging} onClick={() => void handleAiTriage(false, true)}>
                  <Play className="h-3 w-3" />{ts.dryPrescreen}
                </Button>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 bg-white px-3 py-2.5">
                <div className="min-w-0">
                  <div className="text-xs font-medium text-stone-800">{ts.catchupTitle}</div>
                  <div className="mt-0.5 font-mono text-2xs text-stone-500">
                    {ts.last(formatShortTime(data.event_state.last_catchup_at), data.event_state.last_catchup_result || "—")}
                  </div>
                </div>
                <div className="flex items-center gap-1.5">
                  <Button variant="ghost" size="xs" disabled={catchupRunning} onClick={() => void handleCatchup(true)}>{ts.dryRun}</Button>
                  <Button variant="secondary" size="xs" disabled={catchupRunning} loading={catchupRunning} onClick={() => void handleCatchup(false)}>{ts.runNow}</Button>
                </div>
              </div>
            </div>

            {cmdOutput && (
              <div className="overflow-hidden rounded-lg border border-stone-800 bg-stone-950">
                <div className="flex items-center justify-between border-b border-stone-800 px-3 py-1.5 text-2xs text-stone-400">
                  <span className="font-medium text-stone-300">{cmdOutput.title}</span>
                  <div className="flex items-center gap-1">
                    <button type="button" onClick={() => copyOutput.copy(cmdOutput.text)} className="inline-flex cursor-pointer items-center gap-1 rounded px-1.5 py-0.5 text-stone-400 transition hover:bg-stone-800 hover:text-stone-200">
                      <CopyIcon copied={copyOutput.copied} className="h-3 w-3" checkClassName="text-emerald-400" />
                      {copyOutput.copied ? ts.copied : ts.copy}
                    </button>
                    <button type="button" onClick={() => setCmdOutput(null)} aria-label={ts.closeOutput} className="cursor-pointer rounded p-0.5 text-stone-400 transition hover:bg-stone-800 hover:text-stone-200">
                      <X className="h-3 w-3" />
                    </button>
                  </div>
                </div>
                <pre className="max-h-36 overflow-auto p-2.5 font-mono text-xs leading-relaxed text-emerald-300">{cmdOutput.text}</pre>
              </div>
            )}
          </section>

          <CodingLoopMetricsCard />

          {/* Mail Collectors Status (shown when at least one mail account is active) */}
          {mailAccounts.length > 0 && (
            <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-1.5 text-sm font-semibold text-stone-900">
                  <Mail className="h-3.5 w-3.5 text-stone-500" />
                  <span>{ts.mailTitle}</span>
                  <Badge tone={healthyMailCount === mailAccounts.length ? "success" : healthyMailCount > 0 ? "warn" : "neutral"}>
                    {ts.mailHealthy(healthyMailCount, mailAccounts.length)}
                  </Badge>
                </div>
                <Button variant="ghost" size="xs" onClick={() => onOpenSection("domains")}>
                  {ts.manageMail}
                </Button>
              </div>
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                {mailAccounts.map(({ domainId, accountId, status: st }) => {
                  const meta = mailStatusMeta(st);
                  const errText = st.errors?.[0] || st.warnings?.[0];
                  return (
                    <div key={`${domainId}:${accountId}`} className="flex items-start justify-between gap-2 rounded-lg border border-stone-200/80 bg-stone-50/40 px-3 py-2">
                      <div className="min-w-0 space-y-0.5">
                        <div className="flex items-center gap-1.5">
                          <Badge color={domains.colorOf(domainId)}>{domains.shortOf(domainId)}</Badge>
                          <span className="truncate text-xs font-medium text-stone-800">{mailDisplayName(st.label, accountId)}</span>
                        </div>
                        {errText ? (
                          <div className={`truncate text-2xs ${meta.tone === "danger" ? "text-rose-600" : "text-amber-700"}`} title={errText}>
                            {errText}
                          </div>
                        ) : (
                          <div className="truncate font-mono text-2xs text-stone-400">
                            {st.last_ok_at || st.synced_at
                              ? ts.mailSnapshot(formatShortTime(st.last_ok_at || st.synced_at), st.messages_count ?? 0)
                              : ts.mailWaiting}
                          </div>
                        )}
                      </div>
                      <Badge tone={meta.tone} className="mt-0.5 shrink-0 rounded-full px-2">
                        {meta.text}
                      </Badge>
                    </div>
                  );
                })}
              </div>
            </section>
          )}

          {/* Feishu Live Streams */}
          <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-1.5 text-sm font-semibold text-stone-900">
                <Activity className="h-3.5 w-3.5 text-emerald-600" />
                <span>{ts.streamsTitle}</span>
                <Badge tone={enabledStreams.length > 0 ? "success" : "neutral"}>{ts.online(enabledStreams.length)}</Badge>
              </div>
              {disabledStreams.length > 0 && (
                <Button variant="ghost" size="xs" onClick={() => setShowDisabledStreams((v) => !v)}>
                  {showDisabledStreams ? ts.hidePending : ts.showPending(disabledStreams.length)}
                </Button>
              )}
            </div>

            {enabledStreams.length === 0 && !showDisabledStreams ? (
              <div className="rounded-lg bg-stone-50 px-3 py-4 text-center text-xs text-stone-400">
                {ts.noStreams(disabledStreams.length)}
              </div>
            ) : (
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                {[...enabledStreams, ...(showDisabledStreams ? disabledStreams : [])].map((s) => (
                  <div key={`${s.profile}-${s.event_key}`} className="flex items-center justify-between gap-2 rounded-lg border border-stone-200/80 bg-stone-50/40 px-3 py-2">
                    <div className="min-w-0">
                      <div className="truncate font-mono text-xs text-stone-800">{s.event_key}</div>
                      {s.note && <div className="truncate text-2xs text-stone-400">{s.note}</div>}
                    </div>
                    <Badge tone={s.enabled ? "success" : "neutral"} className="shrink-0 rounded-full px-2">
                      {s.enabled ? ts.streamOnline : ts.streamPending}
                    </Badge>
                  </div>
                ))}
              </div>
            )}
          </section>
        </div>
      )}

      {/* TAB 2: Chief-of-Staff Schedules */}
      {tab === "schedules" && (
        <div className="space-y-4">
          <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
            <div className="flex items-center gap-2">
              <CalendarClock className="h-4 w-4 text-indigo-600" />
              <h3 className="text-sm font-semibold text-stone-900">{ts.schedulesTitle}</h3>
            </div>

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              {RHYTHM_META.map((item) => {
                const rule = schedulesDraft[item.key];
                return (
                  <div
                    key={item.key}
                    className={`flex flex-col justify-between space-y-3 rounded-xl border p-3.5 transition ${
                      rule.enabled ? "border-stone-200/90 bg-white" : "border-stone-200/70 bg-stone-50/50 opacity-70"
                    }`}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="text-sm font-semibold text-stone-900">{item.title}</div>
                      <Switch
                        checked={rule.enabled}
                        onCheckedChange={(enabled) => setSchedulesDraft((p) => ({ ...p, [item.key]: { ...p[item.key], enabled } }))}
                        aria-label={ts.enableAria(item.title)}
                      />
                    </div>

                    <div className="flex flex-wrap items-center gap-2 text-xs text-stone-600">
                      {item.key === "reminders" ? (
                        <>
                          <span>{ts.every}</span>
                          <Input
                            size="sm" type="number" min={1} max={10} value={schedulesDraft.reminders.interval_minutes}
                            onChange={(e) => setSchedulesDraft((p) => ({ ...p, reminders: { ...p.reminders, interval_minutes: Math.min(10, Math.max(1, Number(e.target.value) || 2)) } }))}
                            wrapperClassName="w-20" className="font-mono"
                          />
                          <span>{ts.minutesCheck}</span>
                        </>
                      ) : item.key === "weekly_review" ? (
                        <>
                          <span>{ts.weekly}</span>
                          <Select
                            size="md"
                            value={String(schedulesDraft.weekly_review.days[0] ?? 7)}
                            onValueChange={(v) => setSchedulesDraft((p) => ({ ...p, weekly_review: { ...p.weekly_review, days: [Number(v) || 7] } }))}
                            options={weekdayOptions()}
                            triggerClassName="w-24"
                          />
                          <Input
                            size="sm" value={schedulesDraft.weekly_review.time}
                            onChange={(e) => setSchedulesDraft((p) => ({ ...p, weekly_review: { ...p.weekly_review, time: e.target.value } }))}
                            placeholder={item.placeholder} wrapperClassName="w-24" className="font-mono"
                          />
                        </>
                      ) : (
                        <>
                          <span>{ts.daily}</span>
                          <Input
                            size="sm" value={schedulesDraft[item.key].time}
                            onChange={(e) => setSchedulesDraft((p) => ({ ...p, [item.key]: { ...p[item.key], time: e.target.value } }))}
                            placeholder={item.placeholder} wrapperClassName="w-24" className="font-mono"
                          />
                          {ts.trigger && <span>{ts.trigger}</span>}
                        </>
                      )}
                    </div>

                    <div className="flex items-center justify-between gap-2 border-t border-stone-100 pt-2.5 text-xs text-stone-400">
                      <span className="font-mono text-2xs">{ts.lastRun(formatShortTime(data.event_state[item.lastField]))}</span>
                      <Button variant="secondary" size="xs" disabled={rhythmRunning !== null} loading={rhythmRunning === item.kind} onClick={() => void handleRunRhythm(item.kind)}>
                        {item.runLabel}
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>

            {cmdOutput && (
              <div className="overflow-hidden rounded-lg border border-stone-800 bg-stone-950">
                <div className="flex items-center justify-between border-b border-stone-800 px-3 py-1.5 text-2xs text-stone-400">
                  <span className="font-medium text-stone-300">{cmdOutput.title}</span>
                  <button type="button" onClick={() => setCmdOutput(null)} aria-label={ts.closeOutput} className="cursor-pointer rounded p-0.5 text-stone-400 transition hover:bg-stone-800 hover:text-stone-200">
                    <X className="h-3 w-3" />
                  </button>
                </div>
                <pre className="max-h-36 overflow-auto p-2.5 font-mono text-xs leading-relaxed text-emerald-300">{cmdOutput.text}</pre>
              </div>
            )}
          </section>
        </div>
      )}

      {/* TAB 3: Desktop, OS Permissions & Searchable Raw Logs */}
      {tab === "system" && (
        <div className="space-y-4">
          {desktopInfo && (
            <section className="space-y-3 rounded-xl border border-stone-200/90 bg-white p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <Monitor className="h-4 w-4 text-stone-700" />
                  <h3 className="text-sm font-semibold text-stone-900">{ts.desktopTitle}</h3>
                  <Badge tone="success" className="rounded-full px-2">{ts.desktopManaged}</Badge>
                </div>
                <span className="rounded-md bg-stone-100 px-2 py-0.5 font-mono text-xs leading-4 text-stone-600">
                  {ts.globalHotkey(desktopInfo.platform === "darwin" ? "⌘⇧J" : "Ctrl+Shift+J")}
                </span>
              </div>
              <div className="flex flex-wrap items-center justify-between gap-3 border-t border-stone-100 pt-3">
                <div className="flex flex-wrap items-center gap-5">
                  <Switch checked={desktopInfo.launchAtLogin} label={ts.launchAtLogin} onCheckedChange={(launchAtLogin) => onPatchDesktop({ launchAtLogin })} />
                  <Switch checked={desktopInfo.releaseWindowOnHide} label={ts.releaseOnHide} onCheckedChange={(releaseWindowOnHide) => onPatchDesktop({ releaseWindowOnHide })} />
                </div>
                <Button variant="secondary" size="xs" onClick={() => void window.zenoDesktop?.testNotification()}>
                  <Bell className="h-3 w-3" />{ts.testNotification}
                </Button>
              </div>
              {desktopInfo.zenoRoot && (
                <div className="flex flex-wrap items-center justify-between gap-3 border-t border-stone-100 pt-3">
                  <div className="min-w-0">
                    <p className="text-xs font-semibold text-stone-700">{ts.dataFolder}</p>
                    <p className="mt-0.5 truncate font-mono text-xs text-stone-500" title={desktopInfo.zenoRoot}>{desktopInfo.zenoRoot}</p>
                    <p className="mt-0.5 text-2xs text-stone-400">{ts.dataFolderHint}</p>
                  </div>
                  <Button variant="secondary" size="xs" onClick={() => void window.zenoDesktop?.openPath("workspace")}>
                    <FolderOpen className="h-3 w-3" />{ts.dataFolder}
                  </Button>
                </div>
              )}
            </section>
          )}

          <CalendarAccessCard onToast={onToast} />

          <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-white">
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-stone-100 bg-stone-50/60 px-4 py-2.5">
              <div className="flex flex-wrap items-center gap-2">
                <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-stone-700">
                  <Terminal className="h-3.5 w-3.5 text-stone-400" />{ts.logsTitle}
                </span>
                <SegmentedControl
                  value={logChannel}
                  onChange={setLogChannel}
                  options={[
                    { value: "all", label: ts.logsAll, count: totalLogsCount },
                    { value: "event", label: ts.logsEvent, count: eventLogs.length },
                    { value: "feishu", label: ts.logsFeishu, count: feishuLogs.length },
                  ]}
                />
              </div>
              <div className="flex items-center gap-1.5">
                <Input
                  size="sm" leftIcon={<Search className="h-3 w-3" />} clearable
                  value={logQuery} onChange={(e) => setLogQuery(e.target.value)} onClear={() => setLogQuery("")}
                  placeholder={ts.logFilterPlaceholder} aria-label={ts.logFilterAria} wrapperClassName="w-40"
                />
                <Button variant="ghost" size="xs" disabled={filteredLogLines.length === 0} onClick={() => copyLogs.copy(filteredLogLines.join("\n"))}>
                  <CopyIcon copied={copyLogs.copied} className="h-3 w-3" />
                  {copyLogs.copied ? ts.copied : ts.copy}
                </Button>
              </div>
            </div>
            <pre className="max-h-[340px] overflow-y-auto whitespace-pre-wrap bg-stone-950 p-4 font-mono text-xs leading-relaxed text-stone-300">
              {filteredLogLines.length > 0 ? filteredLogLines.join("\n") : (logQuery.trim() ? ts.logNoMatch(logQuery.trim()) : ts.noLogs)}
            </pre>
          </section>
        </div>
      )}

      {/* Sticky Save Bar for Schedules */}
      {schedulesDirty && (
        <div className="sticky -bottom-4 z-10 -mx-4 -mb-4 border-t border-stone-200/90 bg-white/95 px-4 py-2.5 backdrop-blur sm:-bottom-5 sm:-mx-5 sm:-mb-5 sm:px-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="inline-flex items-center gap-1.5 text-xs font-medium text-amber-700">
              <StatusDot warn />
              <span>{ts.unsaved}</span>
              <button type="button" onClick={() => setTab("schedules")} className="cursor-pointer underline decoration-amber-400/70 underline-offset-2 transition hover:text-amber-900">
                {ts.tabSchedules}
              </button>
            </span>
            <div className="flex items-center gap-1.5">
              <Button variant="secondary" size="sm" disabled={savingSchedules} onClick={() => setSchedulesDraft(cloneSchedules(savedSchedules))}>
                <RotateCcw className="h-3.5 w-3.5" />{ts.revert}
              </Button>
              <Button variant="primary" size="sm" loading={savingSchedules} onClick={() => void handleSaveSchedules()}>
                {savingSchedules ? ts.saving : ts.saveSchedules}
              </Button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
