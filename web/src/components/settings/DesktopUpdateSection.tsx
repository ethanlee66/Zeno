import { useState } from "react";
import {
  AlertCircle, ArrowUpCircle, Check, ChevronDown, ChevronUp,
  Download, ExternalLink, RefreshCw, RotateCw,
} from "lucide-react";
import { useT } from "../../i18n";
import type { ZenoDesktopInfo, ZenoDesktopSettingsPatch, ZenoUpdateState } from "../../types";
import type { ToastFn } from "../../utils/useTodoActions";
import { MarkdownBody } from "../MarkdownBody";
import { Badge, Button, Switch } from "../ui";
import { SettingRow, SettingSection } from "./SettingRow";

function formatMegabytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 MB";
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatCheckTimestamp(iso: string | null): string | null {
  if (!iso) return null;
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return null;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export interface DesktopUpdateSectionProps {
  desktopInfo: ZenoDesktopInfo;
  updateState: ZenoUpdateState | null;
  onPatchDesktop: (patch: ZenoDesktopSettingsPatch) => Promise<boolean>;
  onUpdateStateChange: (next: ZenoUpdateState) => void;
  onToast: ToastFn;
}

export function DesktopUpdateSection({
  desktopInfo,
  updateState,
  onPatchDesktop,
  onUpdateStateChange,
  onToast,
}: DesktopUpdateSectionProps) {
  const td = useT().settings.general.data;
  const [notesExpanded, setNotesExpanded] = useState(false);
  const [busyAction, setBusyAction] = useState<"check" | "download" | "install" | null>(null);

  const bridge = window.zenoDesktop;
  if (!bridge?.checkForUpdates) return null;

  const status = updateState?.status ?? "idle";
  const currentVersion = updateState?.currentVersion || desktopInfo.version;
  const latestVersion = updateState?.latestVersion ?? null;
  const autoCheck = updateState?.autoCheck ?? desktopInfo.autoCheckUpdates ?? true;
  const installSupported = updateState?.installSupported ?? false;
  const disabledReason = updateState?.installDisabledReason ?? null;
  const releaseUrl = updateState?.releaseUrl ?? null;
  const releaseNotes = updateState?.releaseNotes ?? null;
  const checkedClock = formatCheckTimestamp(updateState?.lastCheckedAt ?? null);

  const isChecking = status === "checking" || busyAction === "check";
  const isDownloading = status === "downloading" || busyAction === "download";
  const isInstalling = status === "installing" || busyAction === "install";
  const hasNewer = status === "available" || status === "downloading" || status === "downloaded" || status === "installing";
  const showNotes = Boolean(releaseNotes && (hasNewer || notesExpanded));

  const totalBytes = updateState?.totalBytes ?? updateState?.assetSize ?? 0;
  const downloadedBytes = updateState?.downloadedBytes ?? 0;
  const progressPct = totalBytes > 0 ? Math.min(100, Math.round((downloadedBytes / totalBytes) * 100)) : 0;

  async function handleCheck() {
    if (!bridge?.checkForUpdates || isChecking || isDownloading || isInstalling) return;
    setBusyAction("check");
    try {
      const next = await bridge.checkForUpdates();
      if (next) {
        onUpdateStateChange(next);
        if (next.status === "up_to_date") {
          onToast(td.upToDateToast(next.currentVersion));
        } else if (next.status === "available" && next.latestVersion) {
          onToast(td.updateFoundToast(next.latestVersion));
        } else if (next.status === "error" && next.error) {
          onToast(next.error, { tone: "error" });
        }
      }
    } finally {
      setBusyAction(null);
    }
  }

  async function handleDownload() {
    if (!bridge?.downloadUpdate || isDownloading || isInstalling) return;
    setBusyAction("download");
    try {
      const next = await bridge.downloadUpdate();
      if (next) {
        onUpdateStateChange(next);
        if (next.status === "error") {
          onToast(next.error || td.downloadFailedToast, { tone: "error" });
        }
      }
    } finally {
      setBusyAction(null);
    }
  }

  async function handleInstall() {
    if (!bridge?.installUpdate || isInstalling) return;
    setBusyAction("install");
    try {
      const res = await bridge.installUpdate();
      if (!res.ok) {
        onToast(res.error || td.installFailedToast, { tone: "error" });
        setBusyAction(null);
      }
    } catch {
      onToast(td.installFailedToast, { tone: "error" });
      setBusyAction(null);
    }
  }

  return (
    <SettingSection
      icon={<ArrowUpCircle className="h-4 w-4" />}
      title={td.updatesTitle}
      subtitle={td.updatesSubtitle}
      action={(
        <Button
          variant="secondary"
          size="sm"
          loading={isChecking}
          disabled={isChecking || isDownloading || isInstalling}
          onClick={() => void handleCheck()}
        >
          {!isChecking && <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />}
          {isChecking ? td.checking : td.checkNow}
        </Button>
      )}
    >
      <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-1">
        <div className="flex flex-wrap items-center justify-between gap-3 py-3">
          <div className="min-w-0 space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-sm font-medium text-stone-900">{td.currentVersionLabel}</span>
              <span className="font-mono text-xs font-medium text-stone-700">v{currentVersion}</span>
              {status === "up_to_date" && (
                <Badge tone="success" className="rounded-full px-2">
                  <Check className="h-3 w-3" aria-hidden="true" />
                  {td.statusUpToDate}
                </Badge>
              )}
              {(status === "available" || status === "downloading") && latestVersion && (
                <Badge tone="warn" className="rounded-full px-2">
                  {td.statusAvailable(latestVersion)}
                </Badge>
              )}
              {(status === "downloaded" || status === "installing") && latestVersion && (
                <Badge tone="success" className="rounded-full px-2">
                  <Check className="h-3 w-3" aria-hidden="true" />
                  {td.statusDownloaded(latestVersion)}
                </Badge>
              )}
              {status === "error" && (
                <Badge tone="danger" className="rounded-full px-2">
                  <AlertCircle className="h-3 w-3" aria-hidden="true" />
                  {td.statusError}
                </Badge>
              )}
            </div>
            {checkedClock && (
              <p className="text-xs tabular-nums text-stone-500">
                {td.lastChecked(checkedClock)}
                {updateState?.assetSize ? ` · ${formatMegabytes(updateState.assetSize)}` : ""}
              </p>
            )}
            {status === "error" && updateState?.error && (
              <p className="text-xs text-rose-700">{updateState.error}</p>
            )}
            {hasNewer && !installSupported && disabledReason && (
              <p className="text-xs text-stone-500">{td.disabledReason[disabledReason]}</p>
            )}
          </div>

          <div className="flex shrink-0 flex-wrap items-center gap-2">
            {status === "up_to_date" && releaseNotes && (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => setNotesExpanded((v) => !v)}
              >
                {notesExpanded ? td.hideReleaseNotes : td.showReleaseNotes}
                {notesExpanded
                  ? <ChevronUp className="h-3.5 w-3.5" aria-hidden="true" />
                  : <ChevronDown className="h-3.5 w-3.5" aria-hidden="true" />}
              </Button>
            )}

            {hasNewer && releaseUrl && (
              <a
                href={releaseUrl}
                target="_blank"
                rel="noreferrer"
                className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-border-default bg-white px-2.5 text-xs font-medium text-stone-700 transition hover:bg-stone-50 hover:text-stone-900 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
              >
                <span>{td.openReleasePage}</span>
                <ExternalLink className="h-3.5 w-3.5 text-stone-400" aria-hidden="true" />
              </a>
            )}

            {(status === "available" || (status === "error" && latestVersion)) && latestVersion && installSupported && (
              <Button
                variant="primary"
                size="sm"
                loading={isDownloading}
                disabled={isDownloading || isInstalling}
                onClick={() => void handleDownload()}
              >
                {!isDownloading && <Download className="h-3.5 w-3.5" aria-hidden="true" />}
                {td.downloadUpdate(latestVersion)}
              </Button>
            )}

            {(status === "downloaded" || status === "installing") && latestVersion && (
              <Button
                variant="primary"
                size="sm"
                loading={isInstalling}
                disabled={isInstalling}
                onClick={() => void handleInstall()}
              >
                {!isInstalling && <RotateCw className="h-3.5 w-3.5" aria-hidden="true" />}
                {isInstalling ? td.installing : td.installAndRestart(latestVersion)}
              </Button>
            )}
          </div>
        </div>

        {isDownloading && (
          <div className="space-y-1.5 py-3">
            <div className="flex items-center justify-between text-xs tabular-nums text-stone-600">
              <span>{td.downloading}</span>
              <span>
                {totalBytes > 0
                  ? `${formatMegabytes(downloadedBytes)} / ${formatMegabytes(totalBytes)} (${progressPct}%)`
                  : formatMegabytes(downloadedBytes)}
              </span>
            </div>
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-stone-100">
              <div
                className="h-full rounded-full bg-brand transition-[width] duration-150"
                style={{ width: `${totalBytes > 0 ? Math.max(4, progressPct) : 35}%` }}
              />
            </div>
          </div>
        )}

        {showNotes && releaseNotes && (
          <div className="space-y-2 py-3">
            <div className="flex items-center justify-between">
              <span className="text-xs font-semibold text-stone-700">
                {td.releaseNotesTitle(latestVersion || currentVersion)}
              </span>
            </div>
            <div className="max-h-60 overflow-y-auto pr-1">
              <MarkdownBody markdown={releaseNotes} className="text-xs leading-relaxed text-stone-700" />
            </div>
          </div>
        )}

        <SettingRow label={td.autoCheckLabel} hint={td.autoCheckHint}>
          <Switch
            checked={autoCheck}
            aria-label={td.autoCheckLabel}
            onCheckedChange={(checked) => void onPatchDesktop({ autoCheckUpdates: checked })}
          />
        </SettingRow>
      </div>
    </SettingSection>
  );
}
