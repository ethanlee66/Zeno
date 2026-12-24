import { useMemo, useState } from "react";
import {
  Activity, ChevronRight, Clock, FileSearch, Mail, Play, Radio, RotateCw,
} from "lucide-react";
import { restartDaemon } from "../../logsApi";
import { useDomains } from "../../domains";
import { tr, useT } from "../../i18n";
import type { DaemonInfo, DomainId, MailAccountStatus, OverviewResponse } from "../../types";
import { errMsg, formatShortTime } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { StatusDot } from "../FormBits";
import type { SettingsSection } from "../SettingsModal";
import { Badge, Button, Tooltip, type BadgeTone } from "../ui";
import { SettingSection } from "../settings/SettingRow";
import { CommandOutput, type CmdOutput } from "./CommandOutput";

const LIVE_DAEMON_KEYS = new Set(["feishu_events", "wecom_events", "feishu_bot"]);
const FEATURED_JOB_KEYS = new Set(["prescreen", "catchup"]);

const RESTARTABLE_MAP: Record<string, "feishu-events" | "wecom-events"> = {
  feishu_events: "feishu-events",
  wecom_events: "wecom-events",
};

const failedExit = (d: DaemonInfo): boolean => Boolean(d.last_exit && d.last_exit !== "0" && d.last_exit !== "-");

// StatusDot precedence is error > ok > warn, so each state sets exactly one flag.
function daemonDot(d: DaemonInfo): { ok?: boolean; warn?: boolean; error?: boolean } {
  if (d.running) return { ok: true };
  if (!d.loaded) return {};
  if (LIVE_DAEMON_KEYS.has(d.key)) return failedExit(d) ? { error: true } : { warn: true };
  return failedExit(d) ? { warn: true } : { ok: true };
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

export interface StatusOverviewTabProps {
  data: OverviewResponse;
  triaging: boolean;
  catchupRunning: boolean;
  cmdOutput: CmdOutput | null;
  onClearOutput: () => void;
  onDryPrescreen: () => void;
  onRunCatchup: (dryRun: boolean) => void;
  onOpenSection: (section: SettingsSection) => void;
  onInspectLog: (daemonKey: string) => void;
  onReload: () => Promise<void>;
  onToast: ToastFn;
}

export function StatusOverviewTab({
  data,
  triaging,
  catchupRunning,
  cmdOutput,
  onClearOutput,
  onDryPrescreen,
  onRunCatchup,
  onOpenSection,
  onInspectLog,
  onReload,
  onToast,
}: StatusOverviewTabProps) {
  const domains = useDomains();
  const ts = useT().settings.status;
  const [showDisabledStreams, setShowDisabledStreams] = useState(false);
  const [restartingKey, setRestartingKey] = useState<string | null>(null);

  const streams = data.events_config.feishu_streams ?? [];
  const enabledStreams = useMemo(() => streams.filter((s) => s.enabled), [streams]);
  const disabledStreams = useMemo(() => streams.filter((s) => !s.enabled), [streams]);

  const mailAccounts = useMemo(() => {
    const chDomains = data.channels?.domains ?? {};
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
  }, [data.channels?.domains, domains.list]);

  const healthyMailCount = useMemo(
    () => mailAccounts.filter((m) => mailStatusMeta(m.status).healthy).length,
    [mailAccounts],
  );

  const daemonByKey = useMemo(() => {
    const map = new Map<string, DaemonInfo>();
    for (const d of data.daemons) map.set(d.key, d);
    return map;
  }, [data.daemons]);

  const liveDaemons = useMemo(
    () => data.daemons.filter((d) => LIVE_DAEMON_KEYS.has(d.key)),
    [data.daemons],
  );

  const otherJobDaemons = useMemo(
    () => data.daemons.filter((d) => !LIVE_DAEMON_KEYS.has(d.key) && !FEATURED_JOB_KEYS.has(d.key)),
    [data.daemons],
  );

  const alerts = data.health?.alerts ?? [];
  const hasErrorAlert = alerts.some((a) => a.level === "error");
  const runningDaemons = data.daemons.filter((d) => d.running).length;
  const loadedDaemons = data.daemons.filter((d) => d.running || d.loaded).length;

  const prescreenDaemon = daemonByKey.get("prescreen");
  const catchupDaemon = daemonByKey.get("catchup");

  async function handleRestart(daemon: DaemonInfo) {
    const target = RESTARTABLE_MAP[daemon.key];
    if (!target) return;
    setRestartingKey(daemon.key);
    try {
      const res = await restartDaemon(target);
      if (res.ok) {
        onToast(ts.restartDone(daemon.title));
        await onReload();
      } else {
        onToast(res.error || ts.restartFailed, { tone: "error" });
      }
    } catch (err) {
      onToast(errMsg(err, ts.restartFailed), { tone: "error" });
    } finally {
      setRestartingKey(null);
    }
  }

  function lastRunForJob(key: string): string | undefined {
    if (key === "reminders") return data.event_state.last_reminders_at;
    if (key === "housekeeping") return data.event_state.last_housekeeping_at;
    return undefined;
  }

  function daemonStatusText(d: DaemonInfo): string {
    if (d.running) return ts.daemonRunning(d.pid);
    if (LIVE_DAEMON_KEYS.has(d.key)) return d.loaded ? ts.serviceStopped : ts.serviceDisabled;
    if (d.loaded) return ts.daemonLoaded;
    return ts.daemonUnloaded;
  }

  return (
    <div className="space-y-6">
      {/* Unified Summary Strip */}
      <section className="overflow-hidden rounded-xl border border-stone-200/90 bg-stone-50/50">
        <div className="grid grid-cols-2 divide-y divide-stone-200/70 lg:grid-cols-4 lg:divide-x lg:divide-y-0">
          <div className="px-4 py-3">
            <div className="text-xs text-stone-500">{ts.summaryHealth}</div>
            <div className="mt-1 flex items-center gap-1.5 text-sm font-medium text-stone-900">
              <StatusDot ok={alerts.length === 0} warn={alerts.length > 0} error={hasErrorAlert} />
              <span className="truncate tabular-nums">
                {alerts.length === 0 ? ts.summaryHealthy : ts.summaryAlerts(alerts.length)}
              </span>
            </div>
          </div>

          <div className="px-4 py-3">
            <div className="text-xs text-stone-500">{ts.summaryServices}</div>
            <div className="mt-1 truncate text-sm font-medium tabular-nums text-stone-900">
              {ts.summaryServicesValue(runningDaemons, loadedDaemons)}
            </div>
          </div>

          <div className="px-4 py-3">
            <div className="text-xs text-stone-500">{ts.summaryBrain}</div>
            {data.brain ? (
              <Tooltip content={ts.goBrain}>
                <button
                  type="button"
                  onClick={() => onOpenSection("brain")}
                  className="-mx-1.5 mt-0.5 flex max-w-full cursor-pointer items-center gap-1.5 rounded-md px-1.5 py-0.5 text-left text-sm font-medium text-stone-900 transition hover:bg-stone-200/60"
                >
                  <StatusDot ok={data.brain.ready} warn={data.brain.running?.running} />
                  <span className="truncate font-mono text-xs">
                    {data.brain.running?.running ? ts.brainRunning(data.brain.label) : data.brain.label}
                  </span>
                  <ChevronRight className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                </button>
              </Tooltip>
            ) : (
              <div className="mt-1 text-sm text-stone-400">—</div>
            )}
          </div>

          <div className="px-4 py-3">
            <div className="text-xs text-stone-500">{ts.summaryLastSync}</div>
            <div className="mt-1 truncate text-sm font-medium tabular-nums text-stone-900">
              {formatShortTime(data.sync_status.last_sync_at)}
            </div>
          </div>
        </div>
      </section>

      {/* Live Stream Services */}
      {liveDaemons.length > 0 && (
        <SettingSection
          icon={<Radio className="h-4 w-4" />}
          title={ts.liveServicesTitle}
          subtitle={ts.liveServicesHint}
        >
          <div className="divide-y divide-stone-100 overflow-hidden rounded-xl border border-stone-200/90 bg-white">
            {liveDaemons.map((d) => {
              const enabled = d.running || d.loaded;
              const canRestart = enabled && Boolean(RESTARTABLE_MAP[d.key]);
              return (
                <div key={d.key} className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
                  <div className="flex min-w-0 flex-1 items-center gap-2.5">
                    <StatusDot {...daemonDot(d)} />
                    <div className="min-w-0">
                      <div className="text-sm font-medium text-stone-900">{d.title}</div>
                      <div className="mt-0.5 flex flex-wrap items-center gap-2 text-xs text-stone-500">
                        <span className="tabular-nums">{daemonStatusText(d)}</span>
                        {enabled && failedExit(d) && (
                          <Badge tone="warn">{ts.daemonLastExit(d.last_exit!)}</Badge>
                        )}
                      </div>
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    {canRestart && (
                      <Button
                        variant="ghost"
                        size="xs"
                        loading={restartingKey === d.key}
                        disabled={restartingKey !== null}
                        onClick={() => void handleRestart(d)}
                      >
                        <RotateCw className="h-3 w-3" />
                        {restartingKey === d.key ? ts.restarting : ts.restart}
                      </Button>
                    )}
                    <Button variant="ghost" size="xs" onClick={() => onInspectLog(d.key)}>
                      <FileSearch className="h-3 w-3" />
                      {ts.viewLog}
                    </Button>
                  </div>
                </div>
              );
            })}
          </div>
        </SettingSection>
      )}

      {/* Background Jobs & Triggers (New message triage, Catch-up + remaining scheduled daemons unified) */}
      <SettingSection
        icon={<Clock className="h-4 w-4" />}
        title={ts.scheduledJobsTitle}
        subtitle={ts.scheduledJobsHint}
      >
        <div className="divide-y divide-stone-100 overflow-hidden rounded-xl border border-stone-200/90 bg-white">
          {/* New message triage row */}
          <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
            <div className="flex min-w-0 flex-1 items-center gap-2.5">
              <StatusDot {...(prescreenDaemon ? daemonDot(prescreenDaemon) : { ok: true })} />
              <div className="min-w-0">
                <div className="text-sm font-medium text-stone-900">
                  {ts.prescreenTitle}
                </div>
                <div className="mt-0.5 text-xs text-stone-500">
                  {ts.prescreenHint(data.events_config.triage_prescreen?.interval_minutes ?? 30)}
                </div>
                <div className="mt-0.5 truncate text-xs tabular-nums text-stone-500">
                  {ts.last(formatShortTime(data.event_state.last_prescreen_at), data.event_state.last_prescreen_result || ts.pending)}
                </div>
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              <Button variant="secondary" size="xs" disabled={triaging} onClick={onDryPrescreen}>
                <Play className="h-3 w-3" />{ts.dryPrescreen}
              </Button>
              <Tooltip content={ts.viewLog}>
                <Button variant="ghost" size="icon-sm" aria-label={ts.viewLog} onClick={() => onInspectLog("prescreen")}>
                  <FileSearch className="h-3.5 w-3.5" />
                </Button>
              </Tooltip>
            </div>
          </div>

          {/* Catch-up row */}
          <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
            <div className="flex min-w-0 flex-1 items-center gap-2.5">
              <StatusDot {...(catchupDaemon ? daemonDot(catchupDaemon) : { ok: true })} />
              <div className="min-w-0">
                <div className="text-sm font-medium text-stone-900">{ts.catchupTitle}</div>
                <div className="mt-0.5 truncate text-xs tabular-nums text-stone-500">
                  {ts.last(formatShortTime(data.event_state.last_catchup_at), data.event_state.last_catchup_result || "—")}
                </div>
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              <Button variant="ghost" size="xs" disabled={catchupRunning} onClick={() => onRunCatchup(true)}>
                {ts.dryRun}
              </Button>
              <Button variant="secondary" size="xs" disabled={catchupRunning} loading={catchupRunning} onClick={() => onRunCatchup(false)}>
                {ts.runNow}
              </Button>
              <Tooltip content={ts.viewLog}>
                <Button variant="ghost" size="icon-sm" aria-label={ts.viewLog} onClick={() => onInspectLog("catchup")}>
                  <FileSearch className="h-3.5 w-3.5" />
                </Button>
              </Tooltip>
            </div>
          </div>

          {/* Other scheduled daemons */}
          {otherJobDaemons.map((d) => {
            const lastAt = lastRunForJob(d.key);
            return (
              <div key={d.key} className="flex flex-wrap items-center justify-between gap-3 px-4 py-2.5">
                <div className="flex min-w-0 flex-1 items-center gap-2.5">
                  <StatusDot {...daemonDot(d)} />
                  <div className="min-w-0">
                    <div className="text-sm font-medium text-stone-900">{d.title}</div>
                    <div className="mt-0.5 flex flex-wrap items-center gap-2 text-xs tabular-nums text-stone-500">
                      <span>{daemonStatusText(d)}</span>
                      {lastAt && <span>· {ts.lastRun(formatShortTime(lastAt))}</span>}
                      {failedExit(d) && <Badge tone="warn">{ts.daemonLastExit(d.last_exit!)}</Badge>}
                    </div>
                  </div>
                </div>
                <Tooltip content={ts.viewLog}>
                  <Button variant="ghost" size="icon-sm" aria-label={ts.viewLog} onClick={() => onInspectLog(d.key)}>
                    <FileSearch className="h-3.5 w-3.5" />
                  </Button>
                </Tooltip>
              </div>
            );
          })}
        </div>

        {cmdOutput && <CommandOutput output={cmdOutput} onClose={onClearOutput} />}
      </SettingSection>

      {/* Mail Collectors (clean full-width hairline list — no half-empty grid) */}
      {mailAccounts.length > 0 && (
        <SettingSection
          icon={<Mail className="h-4 w-4" />}
          title={ts.mailTitle}
          action={(
            <div className="flex items-center gap-2">
              <Badge tone={healthyMailCount === mailAccounts.length ? "success" : healthyMailCount > 0 ? "warn" : "neutral"}>
                {ts.mailHealthy(healthyMailCount, mailAccounts.length)}
              </Badge>
              <Button variant="ghost" size="xs" onClick={() => onOpenSection("sources")}>
                {ts.manageMail}
              </Button>
            </div>
          )}
        >
          <div className="divide-y divide-stone-100 overflow-hidden rounded-xl border border-stone-200/90 bg-white">
            {mailAccounts.map(({ domainId, accountId, status: st }) => {
              const meta = mailStatusMeta(st);
              const errText = st.errors?.[0] || st.warnings?.[0];
              return (
                <div key={`${domainId}:${accountId}`} className="flex items-center justify-between gap-3 px-4 py-3">
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="flex items-center gap-2">
                      <Badge color={domains.colorOf(domainId)}>{domains.shortOf(domainId)}</Badge>
                      <span className="truncate text-sm font-medium text-stone-900">
                        {mailDisplayName(st.label, accountId)}
                      </span>
                    </div>
                    {errText ? (
                      <div className={`truncate text-xs ${meta.tone === "danger" ? "text-rose-600" : "text-amber-700"}`} title={errText}>
                        {errText}
                      </div>
                    ) : (
                      <div className="truncate text-xs tabular-nums text-stone-500">
                        {st.last_ok_at || st.synced_at
                          ? ts.mailSnapshot(formatShortTime(st.last_ok_at || st.synced_at), st.messages_count ?? 0)
                          : ts.mailWaiting}
                      </div>
                    )}
                  </div>
                  <Badge tone={meta.tone} className="shrink-0 rounded-full px-2.5">
                    {meta.text}
                  </Badge>
                </div>
              );
            })}
          </div>
        </SettingSection>
      )}

      {/* Feishu Live Streams */}
      <SettingSection
        icon={<Activity className="h-4 w-4" />}
        title={ts.streamsTitle}
        action={(
          <div className="flex items-center gap-2">
            <Badge tone={enabledStreams.length > 0 ? "success" : "neutral"}>{ts.online(enabledStreams.length)}</Badge>
            {disabledStreams.length > 0 && (
              <Button variant="ghost" size="xs" onClick={() => setShowDisabledStreams((v) => !v)}>
                {showDisabledStreams ? ts.hidePending : ts.showPending(disabledStreams.length)}
              </Button>
            )}
          </div>
        )}
      >
        {enabledStreams.length === 0 && !showDisabledStreams ? (
          <div className="rounded-xl border border-dashed border-stone-200 bg-stone-50/50 px-4 py-5 text-center text-xs text-stone-500">
            {ts.noStreams(disabledStreams.length)}
          </div>
        ) : (
          <div className="divide-y divide-stone-100 overflow-hidden rounded-xl border border-stone-200/90 bg-white">
            {[...enabledStreams, ...(showDisabledStreams ? disabledStreams : [])].map((s) => (
              <div key={`${s.profile}-${s.event_key}`} className="flex items-center justify-between gap-3 px-4 py-3">
                <div className="min-w-0 flex-1 space-y-0.5">
                  <div className="truncate font-mono text-xs font-medium text-stone-900">{s.event_key}</div>
                  {s.note && <div className="truncate text-xs text-stone-500">{s.note}</div>}
                </div>
                <Badge tone={s.enabled ? "success" : "neutral"} className="shrink-0 rounded-full px-2.5">
                  {s.enabled ? ts.streamOnline : ts.streamPending}
                </Badge>
              </div>
            ))}
          </div>
        )}
      </SettingSection>
    </div>
  );
}
