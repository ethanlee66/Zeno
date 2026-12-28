import type { ReactNode } from "react";
import {
  AlertCircle, ArrowUpCircle, CheckCircle2, Download, ExternalLink, Loader2, RefreshCw, RotateCw,
} from "lucide-react";
import { MarkdownBody } from "../components/MarkdownBody";
import { ZenoLogo } from "../components/ZenoLogo";
import { Badge, Button, Tooltip } from "../components/ui";
import { useT } from "../i18n";
import type { ZenoUpdateState, ZenoUpdateStatus } from "../types";
import { formatUpdateBytes, getUpdateDownloadProgress } from "../utils/updatePrompt";
import { useUpdateWindowState } from "./store";

/** Fire and forget: progress and failures come back through the pushed update state. */
function send(call: (() => Promise<unknown>) | undefined): void {
  void call?.().catch(() => {});
}

function StatusIcon({ status }: { status: ZenoUpdateStatus }) {
  const tile = (tone: string, icon: ReactNode) => (
    <div aria-hidden="true" className={`flex size-10 shrink-0 items-center justify-center rounded-xl ${tone}`}>{icon}</div>
  );
  switch (status) {
    case "available":
      return <div aria-hidden="true" className="shrink-0"><ZenoLogo size={40} busy={false} /></div>;
    case "downloading":
      return tile("bg-brand-tint text-brand", <Download className="h-5 w-5" />);
    case "downloaded":
    case "installing":
    case "up_to_date":
      return tile("bg-emerald-50 text-emerald-600", <CheckCircle2 className="h-5 w-5" />);
    case "error":
      return tile("bg-rose-50 text-rose-600", <AlertCircle className="h-5 w-5" />);
    case "checking":
      return tile("bg-pill text-stone-500", <Loader2 className="h-5 w-5 animate-spin" />);
    case "idle":
      return tile("bg-pill text-stone-500", <ArrowUpCircle className="h-5 w-5" />);
  }
}

function DownloadProgress({ state }: { state: ZenoUpdateState }) {
  const tu = useT().shell.update;
  const { percent, downloadedBytes, totalBytes } = getUpdateDownloadProgress(state);
  return (
    <div className="shrink-0 space-y-2 rounded-xl border border-border-subtle bg-subtle/60 px-3.5 py-3">
      <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-stone-600">
        <span>{tu.downloadingHint}</span>
        <span className="shrink-0 font-medium tabular-nums text-stone-800">
          {percent !== null
            ? `${formatUpdateBytes(downloadedBytes)} / ${formatUpdateBytes(totalBytes)} (${percent}%)`
            : formatUpdateBytes(downloadedBytes)}
        </span>
      </div>
      <div className="h-2 w-full overflow-hidden rounded-full bg-stone-200/80">
        <div
          className="h-full rounded-full bg-brand transition-[width] duration-150"
          style={{ width: `${percent !== null ? Math.max(4, percent) : 35}%` }}
        />
      </div>
    </div>
  );
}

function FooterActions({ status, state }: { status: ZenoUpdateStatus; state: ZenoUpdateState | null }) {
  const t = useT();
  const tu = t.shell.update;
  const bridge = window.zenoDesktop;
  const latestVer = state?.latestVersion ?? null;
  const close = () => send(bridge?.closeUpdateWindow);

  switch (status) {
    case "downloading":
      return <Button variant="secondary" size="sm" onClick={close}>{tu.runInBackground}</Button>;
    case "downloaded":
    case "installing": {
      const isInstalling = status === "installing";
      return (
        <>
          <Button variant="secondary" size="sm" disabled={isInstalling} onClick={close}>{tu.restartLater}</Button>
          {latestVer && (
            <Button variant="primary" size="sm" loading={isInstalling} onClick={() => send(bridge?.installUpdate)}>
              {!isInstalling && <RotateCw className="h-3.5 w-3.5" aria-hidden="true" />}
              {isInstalling ? tu.installing : tu.installAndRestart(latestVer)}
            </Button>
          )}
        </>
      );
    }
    case "available":
      return (
        <>
          <Button variant="secondary" size="sm" onClick={close}>{state?.pending ? tu.remindLater : t.common.close}</Button>
          {latestVer && state?.installSupported ? (
            <Button variant="primary" size="sm" onClick={() => send(bridge?.downloadUpdate)}>
              <Download className="h-3.5 w-3.5" aria-hidden="true" />
              {tu.downloadUpdate(latestVer)}
            </Button>
          ) : state?.releaseUrl ? (
            <a
              href={state.releaseUrl}
              target="_blank"
              rel="noreferrer"
              className="inline-flex h-7 items-center gap-1.5 rounded-lg bg-brand px-2.5 text-sub font-medium text-on-brand shadow-brand-btn transition hover:bg-brand-hover active:scale-[0.98] focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
            >
              <span>{tu.openReleasePage}</span>
              <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
            </a>
          ) : null}
        </>
      );
    default: {
      const isChecking = status === "checking";
      return (
        <>
          <Button variant="secondary" size="sm" onClick={close}>{t.common.close}</Button>
          <Button variant="primary" size="sm" loading={isChecking} onClick={() => send(bridge?.checkForUpdates)}>
            {!isChecking && <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />}
            {isChecking ? tu.checking : status === "idle" ? tu.checkForUpdates : tu.recheck}
          </Button>
        </>
      );
    }
  }
}

/**
 * Standalone Sparkle-style desktop Software Update window (`/update.html`).
 * Runs in its own Electron BrowserWindow outside the main console, with native window drag chrome.
 */
export function UpdateWindowApp() {
  const tu = useT().shell.update;
  const state = useUpdateWindowState();
  const bridge = window.zenoDesktop;
  const platform = bridge?.platform ?? null;
  const status = state?.status ?? "checking";
  const currentVer = state?.currentVersion ?? null;
  const latestVer = state?.latestVersion ?? null;
  const releaseNotes = state?.releaseNotes?.trim() || null;

  const isAvailable = status === "available";
  const isDownloaded = status === "downloaded" || status === "installing";

  const title = {
    idle: tu.checkForUpdates,
    checking: tu.checkingTitle,
    up_to_date: tu.upToDateTitle,
    available: tu.availableTitle,
    downloading: tu.downloadingTitle(latestVer),
    downloaded: tu.downloadedTitle(latestVer),
    installing: tu.downloadedTitle(latestVer),
    error: tu.errorTitle,
  }[status];

  return (
    <div
      data-update-window={status}
      className="flex h-dvh flex-col overflow-hidden bg-white text-stone-900 select-none"
    >
      {/* Native draggable window titlebar strip (macOS traffic lights / Windows overlay clearance) */}
      {platform !== "linux" && (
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
          <StatusIcon status={status} />
          <div className="min-w-0 flex-1">
            <h1 className="text-base font-semibold leading-snug text-stone-900">{title}</h1>
            <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-stone-500">
              {isAvailable && currentVer && latestVer && (
                <span className="font-mono tabular-nums text-stone-600">
                  v{currentVer} → v{latestVer}
                </span>
              )}
              {isAvailable && state?.assetSize ? (
                <span className="tabular-nums">· {formatUpdateBytes(state.assetSize)}</span>
              ) : null}
              {status === "downloading" && (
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
              {status === "up_to_date" && currentVer && <span>{tu.upToDateHint(currentVer)}</span>}
              {status === "idle" && currentVer && <span>{tu.currentVersion(currentVer)}</span>}
            </div>
          </div>
        </div>

        {state?.error && (
          <div role="alert" className="shrink-0 rounded-xl border border-rose-200 bg-rose-50 px-3.5 py-2.5 text-xs leading-5 text-rose-700 select-text">
            {state.error}
          </div>
        )}

        {isAvailable && !state?.installSupported && state?.installDisabledReason && (
          <div className="shrink-0 rounded-xl border border-border-subtle bg-subtle px-3.5 py-2.5 text-xs leading-5 text-stone-600">
            {tu.disabledReason[state.installDisabledReason]}
          </div>
        )}

        {status === "downloading" && state && <DownloadProgress state={state} />}

        {(isAvailable || isDownloaded || (status === "up_to_date" && releaseNotes)) && (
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
        {isAvailable && state?.pending ? (
          <Tooltip content={tu.skipVersionTip} side="top">
            <Button variant="ghost" size="sm" onClick={() => send(bridge?.skipUpdateVersion)}>
              {tu.skipVersion}
            </Button>
          </Tooltip>
        ) : (
          <Button variant="ghost" size="sm" disabled={status === "installing"} onClick={() => send(bridge?.openUpdateSettings)}>
            {tu.openUpdateSettings}
          </Button>
        )}
        <div className="ml-auto flex flex-wrap items-center gap-2">
          <FooterActions status={status} state={state} />
        </div>
      </footer>
    </div>
  );
}
