import { useEffect, useMemo, useState } from "react";
import { Download, FolderOpen, RefreshCw, RotateCcw, Sparkles } from "lucide-react";
import {
  fetchSchedules, runAiTriage, runCatchup, runRhythm, saveSchedules,
} from "../api";
import { fetchLogBundle } from "../logsApi";
import { useT } from "../i18n";
import type { OverviewStatus, SchedulesConfig, ZenoDesktopInfo } from "../types";
import { errMsg, formatShortTime } from "../utils/common";
import type { ToastFn } from "../utils/useTodoActions";
import { StatusDot } from "./FormBits";
import { HealthBanner } from "./HealthBanner";
import type { SettingsSection } from "./SettingsModal";
import type { CmdOutput } from "./status/CommandOutput";
import { StatusLogsTab } from "./status/StatusLogsTab";
import { StatusOverviewTab } from "./status/StatusOverviewTab";
import { StatusSchedulesTab, type JobKind } from "./status/StatusSchedulesTab";
import { pickLogSource, useLogInventory } from "./status/useLogInventory";
import { SettingsTabBar } from "./settings/SettingsTabBar";
import { Button, SegmentedControl, Tooltip } from "./ui";

type StatusTab = "overview" | "schedules" | "system";

const DEFAULT_SCHEDULES: SchedulesConfig = {
  reminders: {
    enabled: true,
    interval_minutes: 2,
    min_level: "all",
    quiet_hours: { enabled: false, start: "22:00", end: "08:30" },
  },
};

// Only `reminders` is configurable; drop keys an older backend may still return while preserving min_level & quiet_hours.
const cloneSchedules = (s: SchedulesConfig): SchedulesConfig => ({
  reminders: {
    ...DEFAULT_SCHEDULES.reminders,
    ...s.reminders,
    min_level: s.reminders?.min_level ?? DEFAULT_SCHEDULES.reminders.min_level,
    quiet_hours: {
      enabled: Boolean(s.reminders?.quiet_hours?.enabled),
      start: s.reminders?.quiet_hours?.start || "22:00",
      end: s.reminders?.quiet_hours?.end || "08:30",
    },
  },
});

function downloadMarkdown(filename: string, content: string) {
  const blob = new Blob([content], { type: "text/markdown;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  queueMicrotask(() => URL.revokeObjectURL(url));
}

export interface StatusPanelProps {
  data: OverviewStatus | null;
  desktopInfo: ZenoDesktopInfo | null;
  syncing: boolean;
  onSync: () => Promise<void>;
  onReload: () => Promise<void>;
  onOpenSection: (section: SettingsSection) => void;
  onDismissAlert: (key: string) => Promise<void>;
  onToast: ToastFn;
  onDirtyChange?: (dirty: boolean) => void;
  onBusyChange?: (busy: boolean) => void;
}

export function StatusPanel({
  data, desktopInfo, syncing, onSync, onReload, onOpenSection, onDismissAlert, onToast, onDirtyChange, onBusyChange,
}: StatusPanelProps) {
  const ts = useT().settings.status;
  const [tab, setTab] = useState<StatusTab>("overview");
  const [logSource, setLogSource] = useState("events");
  const { inventory, reload: reloadInventory, cancel: cancelInventory } = useLogInventory();

  const [triaging, setTriaging] = useState(false);
  const [catchupRunning, setCatchupRunning] = useState(false);
  const [jobRunning, setJobRunning] = useState<JobKind | null>(null);
  const [exportingBundle, setExportingBundle] = useState(false);
  const [cmdOutput, setCmdOutput] = useState<CmdOutput | null>(null);

  const [savedSchedules, setSavedSchedules] = useState<SchedulesConfig>(
    () => cloneSchedules(data?.schedules ?? data?.events_config?.schedules ?? DEFAULT_SCHEDULES),
  );
  const [schedulesDraft, setSchedulesDraft] = useState<SchedulesConfig>(
    () => cloneSchedules(data?.schedules ?? data?.events_config?.schedules ?? DEFAULT_SCHEDULES),
  );
  const [savingSchedules, setSavingSchedules] = useState(false);

  const schedulesDirty = useMemo(
    () => JSON.stringify(savedSchedules) !== JSON.stringify(schedulesDraft),
    [savedSchedules, schedulesDraft],
  );

  useEffect(() => { onDirtyChange?.(schedulesDirty); }, [schedulesDirty, onDirtyChange]);
  useEffect(() => {
    onBusyChange?.(catchupRunning || triaging);
    return () => onBusyChange?.(false);
  }, [catchupRunning, triaging, onBusyChange]);

  useEffect(() => {
    reloadInventory();
    void fetchSchedules().then((res) => {
      if (res.schedules) {
        const norm = cloneSchedules(res.schedules);
        setSavedSchedules(norm);
        setSchedulesDraft((cur) => (JSON.stringify(cur) === JSON.stringify(savedSchedules) ? norm : cur));
      }
    }).catch(() => {});
    return cancelInventory;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Adopt newer schedules from the overview poll once there are no unsaved edits.
  const incomingSchedules = data?.schedules ?? data?.events_config?.schedules;
  const [adoptedSchedules, setAdoptedSchedules] = useState(incomingSchedules);
  if (incomingSchedules && incomingSchedules !== adoptedSchedules && !schedulesDirty) {
    const norm = cloneSchedules(incomingSchedules);
    setAdoptedSchedules(incomingSchedules);
    setSavedSchedules(norm);
    setSchedulesDraft(norm);
  }

  function handleInspectLog(daemonKey: string) {
    setLogSource(pickLogSource(inventory, daemonKey));
    setTab("system");
  }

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
        onToast(res.error || res.stderr || ts.triageFailed, { tone: "error" });
      }
    } catch (err) {
      onToast(errMsg(err, ts.triageError), { tone: "error" });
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
      onToast(errMsg(err, ts.catchupError), { tone: "error" });
    } finally {
      setCatchupRunning(false);
    }
  }

  async function handleRunJob(kind: JobKind) {
    setJobRunning(kind);
    const meta = ts.rhythm[kind];
    try {
      const res = await runRhythm(kind);
      if (res.stdout || res.stderr) {
        setCmdOutput({ title: ts.rhythmOutput(meta.title), text: res.stdout || res.stderr || "" });
      }
      if (res.ok) {
        onToast(res.busy ? ts.backgroundBusy : meta.done);
        await onReload();
      } else {
        onToast(res.error || res.stderr || ts.rhythmFailed, { tone: "error" });
      }
    } catch (err) {
      onToast(errMsg(err, ts.rhythmError), { tone: "error" });
    } finally {
      setJobRunning(null);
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
        onToast(res.error || ts.schedulesSaveFailed, { tone: "error" });
      }
    } catch (err) {
      onToast(errMsg(err, ts.schedulesSaveFailed), { tone: "error" });
    } finally {
      setSavingSchedules(false);
    }
  }

  async function handleDownloadBundle() {
    setExportingBundle(true);
    try {
      const res = await fetchLogBundle();
      downloadMarkdown(res.filename, res.markdown);
      onToast(ts.logs.bundleDownloaded(res.filename));
    } catch (err) {
      onToast(errMsg(err, ts.logs.bundleFailed), { tone: "error" });
    } finally {
      setExportingBundle(false);
    }
  }

  if (!data) return null;

  const runningDaemons = data.daemons.filter((d) => d.running || d.loaded).length;
  const logErrorCount = inventory?.summary.total_errors ?? 0;

  return (
    <div className="space-y-5">
      {/* Top Bar */}
      <SettingsTabBar tab={tab}>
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
            },
            {
              value: "system",
              label: ts.tabSystem,
              count: logErrorCount > 0 ? <span className="tabular-nums text-rose-600">{logErrorCount}</span> : undefined,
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
            <span className="text-xs tabular-nums text-stone-400">
              {ts.lastSync(formatShortTime(data.sync_status.last_sync_at))}
            </span>
          )}
          {tab === "system" && (
            <>
              <Tooltip content={ts.logs.bundleHint}>
                <Button
                  variant="secondary"
                  size="sm"
                  loading={exportingBundle}
                  onClick={() => void handleDownloadBundle()}
                >
                  <Download className="h-3.5 w-3.5" />
                  {ts.logs.downloadBundle}
                </Button>
              </Tooltip>
              {desktopInfo && (
                <Button variant="secondary" size="sm" onClick={() => void window.zenoDesktop?.openPath("logs")}>
                  <FolderOpen className="h-3.5 w-3.5" />{ts.openLogs}
                </Button>
              )}
            </>
          )}
        </div>
      </SettingsTabBar>

      {/* Health alerts stay visible across tabs when present */}
      <HealthBanner health={data.health} onOpenSection={onOpenSection} onDismiss={onDismissAlert} />

      {tab === "overview" && (
        <StatusOverviewTab
          data={data}
          triaging={triaging}
          catchupRunning={catchupRunning}
          cmdOutput={cmdOutput}
          onClearOutput={() => setCmdOutput(null)}
          onDryPrescreen={() => void handleAiTriage(false, true)}
          onRunCatchup={(dry) => void handleCatchup(dry)}
          onOpenSection={onOpenSection}
          onInspectLog={handleInspectLog}
          onReload={onReload}
          onToast={onToast}
        />
      )}

      {tab === "schedules" && (
        <StatusSchedulesTab
          data={data}
          schedulesDraft={schedulesDraft}
          jobRunning={jobRunning}
          cmdOutput={cmdOutput}
          onChangeDraft={setSchedulesDraft}
          onRunJob={(kind) => void handleRunJob(kind)}
          onClearOutput={() => setCmdOutput(null)}
        />
      )}

      {tab === "system" && (
        <StatusLogsTab
          inventory={inventory}
          source={logSource}
          onSourceChange={setLogSource}
          onReloadInventory={reloadInventory}
          onToast={onToast}
        />
      )}

      {/* Sticky Save Bar for Schedules */}
      {schedulesDirty && (
        <div className="sticky -bottom-4 z-10 -mx-4 -mb-4 border-t border-stone-200/90 bg-white/95 px-4 py-2.5 backdrop-blur sm:-bottom-5 sm:-mx-5 sm:-mb-5 sm:px-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="inline-flex items-center gap-1.5 text-xs font-medium text-amber-700">
              <StatusDot warn />
              <span>{ts.unsaved}</span>
              <button
                type="button"
                onClick={() => setTab("schedules")}
                className="cursor-pointer underline decoration-amber-400/70 underline-offset-2 transition hover:text-amber-900"
              >
                {ts.tabSchedules}
              </button>
            </span>
            <div className="flex items-center gap-1.5">
              <Button
                variant="secondary"
                size="sm"
                disabled={savingSchedules}
                onClick={() => setSchedulesDraft(cloneSchedules(savedSchedules))}
              >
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
