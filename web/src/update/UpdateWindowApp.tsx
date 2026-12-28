import { useState } from "react";
import {
  AlertCircle, ArrowUpCircle, CheckCircle2, Download, ExternalLink, Loader2, RefreshCw, RotateCw,
} from "lucide-react";
import { MarkdownBody } from "../components/MarkdownBody";
import { ZenoLogo } from "../components/ZenoLogo";
import { Badge, Button, Tooltip } from "../components/ui";
import { useT } from "../i18n";
import {
  formatUpdateBytes,
  getUpdateDownloadProgress,
  normalizeUpdateVersion,
} from "../utils/updatePrompt";
import { setUpdateWindowState, useUpdateWindowState } from "./store";

/**
 * Standalone Sparkle-style desktop Software Update window (`/update.html`).
 * Runs in its own Electron BrowserWindow outside the main console, with native window drag chrome.
 */
export function UpdateWindowApp() {
  const t = useT();
  const tu = t.shell.update;
  const td = t.settings.general.data;
  const updateState = useUpdateWindowState();
  const [busyAction, setBusyAction] = useState<"check" | "download" | "install" | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const bridge = window.zenoDesktop;
  const platform = bridge?.platform ?? null;
  const status = updateState?.status ?? "checking";
  const currentVer = normalizeUpdateVersion(updateState?.currentVersion);
  const latestVer = normalizeUpdateVersion(updateState?.latestVersion);
  const releaseNotes = updateState?.releaseNotes?.trim() || null;
  const releaseUrl = updateState?.releaseUrl ?? null;
  const installSupported = updateState?.installSupported ?? false;
  const disabledReason = updateState?.installDisabledReason ?? null;

  const isChecking = status === "checking" || busyAction === "check";
  const isDownloading = status === "downloading" || busyAction === "download";
  const isDownloaded = status === "downloaded" || status === "installing";
  const isInstalling = status === "installing" || busyAction === "install";
  const isAvailable = status === "available";
  const isError = status === "error";
  const isUpToDate = status === "up_to_date" || status === "idle";

  const { percent, downloadedBytes, totalBytes } = getUpdateDownloadProgress(updateState);
  const barWidth = percent !== null ? Math.max(4, percent) : 35;

  async function handleCheck() {
    if (!bridge?.checkForUpdates || isChecking || isDownloading || isInstalling) return;
    setActionError(null);
    setBusyAction("check");
    try {
      const next = await bridge.checkForUpdates();
      if (next) setUpdateWindowState(next);
    } catch {
      setActionError(td.downloadFailedToast);
    } finally {
      setBusyAction(null);
    }
  }

  async function handleDownload() {
    if (!bridge?.downloadUpdate || isDownloading || isInstalling) return;
    setActionError(null);
    setBusyAction("download");
    try {
      const next = await bridge.downloadUpdate();
      if (next) {
        setUpdateWindowState(next);
        if (next.status === "error") setActionError(next.error || td.downloadFailedToast);
      }
    } catch {
      setActionError(td.downloadFailedToast);
    } finally {
      setBusyAction(null);
    }
  }

  async function handleInstall() {
    if (!bridge?.installUpdate || isInstalling) return;
    setActionError(null);
    setBusyAction("install");
    try {
      const res = await bridge.installUpdate();
      if (!res.ok) {
        setActionError(res.error || td.installFailedToast);
        setBusyAction(null);
      }
    } catch {
      setActionError(td.installFailedToast);
      setBusyAction(null);
    }
  }

  function handleClose() {
    if (isInstalling) return;
    if (bridge?.closeUpdateWindow) void bridge.closeUpdateWindow();
    else window.close();
  }

  function handleSkip(ver: string) {
    if (bridge?.skipUpdateVersion) void bridge.skipUpdateVersion(ver);
    else handleClose();
  }

  function handleOpenSettings() {
    if (bridge?.openUpdateSettings) void bridge.openUpdateSettings();
  }

  const title = isDownloaded
    ? tu.downloadedTitle(latestVer)
    : isDownloading
      ? tu.downloadingTitle(latestVer)
      : isAvailable
        ? tu.availableTitle
        : isError
          ? tu.errorTitle
          : isChecking
            ? tu.checkingTitle
            : tu.upToDateTitle;

  const errorDetail = actionError || (isError ? updateState?.error : null);
  const showTitlebar = platform !== "linux";

  return (
    <div
      data-update-window={status}
      className="flex h-dvh flex-col overflow-hidden bg-white text-stone-900 select-none"
    >
      {/* Native draggable window titlebar strip (macOS traffic lights / Windows overlay clearance) */}
      {showTitlebar && (
        <header
          className={`zeno-drag flex h-10 shrink-0 items-center justify-center border-b border-border-subtle bg-subtle/80 px-4 ${
            platform === "darwin" ? "pl-20 pr-20" : platform === "win32" ? "pr-[140px] justify-start" : ""
          }`}
        >
          <span className="truncate text-xs font-semibold text-stone-600">{tu.windowTitle}</span>
        </header>
      )}

      {/* Main Content */}
      <main className="flex min-h-0 flex-1 flex-col gap-3.5 overflow-hidden px-5 pt-4 pb-4">
        <div className="flex shrink-0 items-start gap-3.5">
          {isDownloaded ? (
            <div aria-hidden="true" className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-emerald-50 text-emerald-600">
              <CheckCircle2 className="h-5 w-5" />
            </div>
          ) : isError ? (
            <div aria-hidden="true" className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-rose-50 text-rose-600">
              <AlertCircle className="h-5 w-5" />
            </div>
          ) : isDownloading ? (
            <div aria-hidden="true" className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-brand-tint text-brand">
              <Download className="h-5 w-5" />
            </div>
          ) : isChecking ? (
            <div aria-hidden="true" className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-pill text-stone-500">
              <Loader2 className="h-5 w-5 animate-spin" />
            </div>
          ) : isAvailable ? (
            <div aria-hidden="true" className="shrink-0">
              <ZenoLogo size={40} busy={false} />
            </div>
          ) : (
            <div aria-hidden="true" className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-emerald-50 text-emerald-600">
              <ArrowUpCircle className="h-5 w-5" />
            </div>
          )}

          <div className="min-w-0 flex-1">
            <h1 className="text-base font-semibold leading-snug text-stone-900">{title}</h1>
            <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-stone-500">
              {isAvailable && currentVer && latestVer && (
                <span className="font-mono tabular-nums text-stone-600">
                  v{currentVer} → v{latestVer}
                </span>
              )}
              {isAvailable && updateState?.assetSize ? (
                <span className="tabular-nums">· {formatUpdateBytes(updateState.assetSize)}</span>
              ) : null}
              {isDownloading && (
                <Badge tone="warn" className="rounded-full px-2">
                  {tu.verifyingBadge}
                </Badge>
              )}
              {isDownloaded && (
                <>
                  <Badge tone="success" className="rounded-full px-2">
                    {tu.verifiedBadge}
                  </Badge>
                  <span>{tu.downloadedHint}</span>
                </>
              )}
              {isUpToDate && currentVer && (
                <span>{tu.upToDateHint(currentVer)}</span>
              )}
            </div>
          </div>
        </div>

        {errorDetail && (
          <div role="alert" className="shrink-0 rounded-xl border border-rose-200 bg-rose-50 px-3.5 py-2.5 text-xs leading-5 text-rose-700 select-text">
            {errorDetail}
          </div>
        )}

        {isAvailable && !installSupported && disabledReason && (
          <div className="shrink-0 rounded-xl border border-border-subtle bg-subtle px-3.5 py-2.5 text-xs leading-5 text-stone-600">
            {td.disabledReason[disabledReason]}
          </div>
        )}

        {isDownloading && (
          <div className="shrink-0 space-y-2 rounded-xl border border-border-subtle bg-subtle/60 px-3.5 py-3">
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-stone-600">
              <span>{tu.downloadingHint}</span>
              <span className="shrink-0 font-medium tabular-nums text-stone-800">
                {totalBytes > 0
                  ? `${formatUpdateBytes(downloadedBytes)} / ${formatUpdateBytes(totalBytes)} (${percent ?? 0}%)`
                  : formatUpdateBytes(downloadedBytes)}
              </span>
            </div>
            <div className="h-2 w-full overflow-hidden rounded-full bg-stone-200/80">
              <div
                className="h-full rounded-full bg-brand transition-[width] duration-150"
                style={{ width: `${barWidth}%` }}
              />
            </div>
          </div>
        )}

        {(isAvailable || isDownloaded || (isUpToDate && releaseNotes)) && (
          <section className="flex min-h-0 flex-1 flex-col gap-1.5">
            <h2 className="shrink-0 text-xs font-semibold text-stone-600">{tu.releaseNotesLabel}</h2>
            <div className="min-h-0 flex-1 overflow-y-auto rounded-xl border border-border-subtle bg-subtle/60 px-3.5 py-2.5 select-text">
              {releaseNotes ? (
                <MarkdownBody markdown={releaseNotes} className="text-xs leading-relaxed text-stone-700" />
              ) : (
                <p className="text-xs leading-relaxed text-stone-500">{tu.noReleaseNotes}</p>
              )}
            </div>
          </section>
        )}
      </main>

      {/* Action Footer */}
      <footer className="zeno-no-drag flex shrink-0 flex-wrap items-center justify-between gap-2 border-t border-border-subtle bg-subtle/60 px-5 py-3">
        <div className="flex items-center gap-1.5">
          {isAvailable && latestVer ? (
            <Tooltip content={tu.skipVersionTip} side="top">
              <Button variant="ghost" size="sm" onClick={() => handleSkip(latestVer)}>
                {tu.skipVersion}
              </Button>
            </Tooltip>
          ) : bridge?.openUpdateSettings ? (
            <Button variant="ghost" size="sm" disabled={isInstalling} onClick={handleOpenSettings}>
              {tu.openUpdateSettings}
            </Button>
          ) : null}
        </div>

        <div className="ml-auto flex flex-wrap items-center gap-2">
          {isDownloading ? (
            <Button variant="secondary" size="sm" onClick={handleClose}>
              {tu.runInBackground}
            </Button>
          ) : isDownloaded ? (
            <>
              <Button variant="secondary" size="sm" disabled={isInstalling} onClick={handleClose}>
                {tu.restartLater}
              </Button>
              {bridge?.installUpdate && latestVer ? (
                <Button
                  variant="primary"
                  size="sm"
                  loading={isInstalling}
                  disabled={isInstalling}
                  onClick={() => void handleInstall()}
                >
                  {!isInstalling && <RotateCw className="h-3.5 w-3.5" aria-hidden="true" />}
                  {isInstalling ? td.installing : td.installAndRestart(latestVer)}
                </Button>
              ) : null}
            </>
          ) : isAvailable ? (
            <>
              <Button variant="secondary" size="sm" onClick={handleClose}>
                {tu.remindLater}
              </Button>
              {latestVer && installSupported && bridge?.downloadUpdate ? (
                <Button
                  variant="primary"
                  size="sm"
                  disabled={busyAction !== null}
                  onClick={() => void handleDownload()}
                >
                  <Download className="h-3.5 w-3.5" aria-hidden="true" />
                  {td.downloadUpdate(latestVer)}
                </Button>
              ) : releaseUrl ? (
                <a
                  href={releaseUrl}
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex h-7 items-center gap-1.5 rounded-lg bg-brand px-2.5 text-sub font-medium text-on-brand shadow-brand-btn transition hover:bg-brand-hover active:scale-[0.98] focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                >
                  <span>{td.openReleasePage}</span>
                  <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
                </a>
              ) : null}
            </>
          ) : (
            <>
              <Button variant="secondary" size="sm" onClick={handleClose}>
                {t.common.close}
              </Button>
              {bridge?.checkForUpdates && (
                <Button
                  variant="primary"
                  size="sm"
                  loading={isChecking}
                  disabled={isChecking}
                  onClick={() => void handleCheck()}
                >
                  {!isChecking && <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />}
                  {isChecking ? td.checking : tu.recheck}
                </Button>
              )}
            </>
          )}
        </div>
      </footer>
    </div>
  );
}
