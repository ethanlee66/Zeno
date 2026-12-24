import { useEffect, useState } from "react";
import { Compass, Download, FileCode2, FileText, Info } from "lucide-react";
import { fetchSettingsExport, fetchSettingsInfo } from "../../api";
import { useT } from "../../i18n";
import type {
  OverviewResponse, SettingsInfoResponse, ZenoDesktopInfo,
  ZenoDesktopSettingsPatch, ZenoUpdateState,
} from "../../types";
import { errMsg, useCopyFeedback } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { Badge, Button, CopyIcon, Skeleton } from "../ui";
import { DesktopUpdateSection } from "./DesktopUpdateSection";
import { SettingRow, SettingSection } from "./SettingRow";

function downloadBlob(filename: string, content: string, mime: string) {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function todayStamp(): string {
  const d = new Date();
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

export interface GeneralDataAboutTabProps {
  data: OverviewResponse | null;
  desktopInfo: ZenoDesktopInfo | null;
  updateState: ZenoUpdateState | null;
  onPatchDesktop: (patch: ZenoDesktopSettingsPatch) => Promise<boolean>;
  onUpdateStateChange: (next: ZenoUpdateState) => void;
  onReopenWelcome: () => void;
  onToast: ToastFn;
}

export function GeneralDataAboutTab({
  data, desktopInfo, updateState, onPatchDesktop, onUpdateStateChange, onReopenWelcome, onToast,
}: GeneralDataAboutTabProps) {
  const td = useT().settings.general.data;
  const [info, setInfo] = useState<SettingsInfoResponse | null>(null);
  const [loadingInfo, setLoadingInfo] = useState(true);
  const [infoError, setInfoError] = useState<string | null>(null);
  const [exporting, setExporting] = useState<"md" | "json" | null>(null);
  const { copied, copy } = useCopyFeedback(1800);

  useEffect(() => {
    let cancelled = false;
    setLoadingInfo(true);
    setInfoError(null);
    fetchSettingsInfo()
      .then((res) => { if (!cancelled) setInfo(res); })
      .catch((err) => { if (!cancelled) setInfoError(errMsg(err, td.loadFailed)); })
      .finally(() => { if (!cancelled) setLoadingInfo(false); });
    return () => { cancelled = true; };
  }, [td.loadFailed]);

  async function handleExport(format: "md" | "json") {
    setExporting(format);
    try {
      const res = await fetchSettingsExport();
      const stamp = todayStamp();
      if (format === "md") {
        const filename = `zeno-backup-${stamp}.md`;
        downloadBlob(filename, res.markdown, "text/markdown;charset=utf-8");
        onToast(td.exportDone(filename));
      } else {
        const filename = `zeno-backup-${stamp}.json`;
        const payload = {
          exported_at: res.exported_at,
          version: res.version,
          todos: res.todos,
          memory: res.memory,
        };
        downloadBlob(filename, `${JSON.stringify(payload, null, 2)}\n`, "application/json;charset=utf-8");
        onToast(td.exportDone(filename));
      }
    } catch (err) {
      onToast(errMsg(err, td.exportFailed), { tone: "error" });
    } finally {
      setExporting(null);
    }
  }

  const alertsCount = data?.health?.alerts?.length ?? 0;
  const runningDaemons = (data?.daemons ?? []).filter((d) => d.running).length;
  const totalDaemons = data?.daemons?.length ?? 0;

  function handleCopyDiagnostics() {
    const lines = [
      td.diagnosticsHeader,
      `Backend: v${info?.version ?? "unknown"} (${info?.platform ?? "?"}/${info?.arch ?? "?"})`,
      desktopInfo ? `Desktop: v${desktopInfo.version} (${desktopInfo.platform}, packaged=${desktopInfo.isPackaged})` : "Desktop: web browser",
      `Mode: ${info?.demo ? "demo" : "live"}`,
      `Locale: ${info?.locale ?? "unknown"}`,
      `Data Root: ${info?.data_root ?? desktopInfo?.zenoRoot ?? "unknown"}`,
      info ? `Workspace: ${info.domains_count} domains, ${info.todos_open} open, ${info.todos_done} done` : null,
      `Daemons: ${runningDaemons}/${totalDaemons} running`,
      `Alerts: ${alertsCount}`,
    ].filter(Boolean);
    copy(lines.join("\n"));
    onToast(td.copiedDiagnostics);
  }

  return (
    <div className="space-y-6">
      {desktopInfo && (
        <DesktopUpdateSection
          desktopInfo={desktopInfo}
          updateState={updateState}
          onPatchDesktop={onPatchDesktop}
          onUpdateStateChange={onUpdateStateChange}
          onToast={onToast}
        />
      )}

      {/* Backup & Export */}
      <SettingSection icon={<Download className="h-4 w-4" />} title={td.exportTitle} subtitle={td.exportHint}>
        <div className="flex flex-wrap items-center gap-2.5 rounded-xl border border-border-default bg-white p-4">
          <Button
            variant="secondary"
            size="md"
            loading={exporting === "md"}
            disabled={exporting !== null}
            onClick={() => void handleExport("md")}
          >
            <FileText className="h-4 w-4 text-stone-500" />
            {exporting === "md" ? td.exporting : td.exportMarkdown}
          </Button>
          <Button
            variant="secondary"
            size="md"
            loading={exporting === "json"}
            disabled={exporting !== null}
            onClick={() => void handleExport("json")}
          >
            <FileCode2 className="h-4 w-4 text-stone-500" />
            {exporting === "json" ? td.exporting : td.exportJson}
          </Button>
        </div>
      </SettingSection>

      {/* Onboarding */}
      <SettingSection icon={<Compass className="h-4 w-4" />} title={td.onboardingTitle}>
        <div className="rounded-xl border border-border-default bg-white px-4 py-3.5">
          <SettingRow label={td.onboardingLabel} hint={td.onboardingHint}>
            <Button variant="secondary" size="sm" onClick={onReopenWelcome}>
              {td.reopenWelcome}
            </Button>
          </SettingRow>
        </div>
      </SettingSection>

      {/* Version & Diagnostics */}
      <SettingSection
        icon={<Info className="h-4 w-4" />}
        title={td.aboutTitle}
        subtitle={td.aboutHint}
        action={(
          <Button variant="secondary" size="sm" disabled={loadingInfo && !desktopInfo} onClick={handleCopyDiagnostics}>
            <CopyIcon copied={copied} />
            {copied ? td.copiedDiagnostics : td.copyDiagnostics}
          </Button>
        )}
      >
        {loadingInfo ? (
          <div className="space-y-2.5 rounded-xl border border-border-default bg-white p-4">
            <Skeleton className="h-5 w-1/2 rounded-md" />
            <Skeleton className="h-5 w-3/4 rounded-md" />
            <Skeleton className="h-5 w-2/3 rounded-md" />
          </div>
        ) : infoError ? (
          <div className="rounded-xl border border-rose-200 bg-rose-50 px-4 py-3 text-xs text-rose-700">
            {infoError}
          </div>
        ) : info ? (
          <dl className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-1 text-xs">
            <div className="flex flex-wrap items-center justify-between gap-2 py-2.5">
              <dt className="text-stone-500">{td.versionLabel}</dt>
              <dd className="font-mono font-medium text-stone-900">v{info.version}</dd>
            </div>
            {desktopInfo && (
              <div className="flex flex-wrap items-center justify-between gap-2 py-2.5">
                <dt className="text-stone-500">{td.desktopVersionLabel}</dt>
                <dd className="font-mono font-medium text-stone-900">v{desktopInfo.version}</dd>
              </div>
            )}
            <div className="flex flex-wrap items-center justify-between gap-2 py-2.5">
              <dt className="text-stone-500">{td.platformLabel}</dt>
              <dd className="font-mono text-stone-800">{info.platform} / {info.arch}</dd>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2 py-2.5">
              <dt className="text-stone-500">{td.modeLabel}</dt>
              <dd>
                <Badge tone={info.demo ? "warn" : "success"} className="rounded-full px-2">
                  {info.demo ? td.modeDemo : td.modeLive}
                </Badge>
              </dd>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2 py-2.5">
              <dt className="text-stone-500">{td.statsLabel}</dt>
              <dd className="tabular-nums text-stone-800">
                {td.statsValue(info.domains_count, info.todos_open, info.todos_done)}
              </dd>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2 py-2.5">
              <dt className="text-stone-500">{td.healthLabel}</dt>
              <dd>
                <Badge tone={alertsCount > 0 ? "warn" : "success"} className="rounded-full px-2">
                  {alertsCount > 0 ? td.healthAlerts(alertsCount) : td.healthOk}
                </Badge>
              </dd>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-3 py-2.5">
              <dt className="shrink-0 text-stone-500">{td.dataRootLabel}</dt>
              <dd className="min-w-0 truncate font-mono text-stone-700" title={info.data_root}>{info.data_root}</dd>
            </div>
          </dl>
        ) : null}
      </SettingSection>
    </div>
  );
}
