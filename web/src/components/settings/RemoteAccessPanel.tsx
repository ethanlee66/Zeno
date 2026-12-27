import { useState } from "react";
import {
  CheckCircle2, ChevronDown, Download, ExternalLink, Plus, RefreshCw, RotateCcw, Save, Smartphone, TriangleAlert, Zap,
} from "lucide-react";
import {
  ApiError, checkRemoteConnectivity, enableRemoteTailscaleServe, fetchRemoteStatus, fetchRemoteTailscale,
  revokeRemoteDevice, saveRemoteConfig,
} from "../../api";
import { useT } from "../../i18n";
import { formatRelative, joinList } from "../../i18n/format";
import type { RemoteCheckResponse, RemoteDevice, RemoteStatusResponse, RemoteTailscaleResponse } from "../../types";
import { errMsg, useCopyFeedback } from "../../utils/common";
import { usePolling } from "../../utils/usePolling";
import type { ToastFn } from "../../utils/useTodoActions";
import { FieldError } from "../FormBits";
import { Badge, Button, Collapsible, CopyIcon, Input, RunningSpinner, Skeleton, Switch, Tooltip, useConfirm } from "../ui";
import { ErrorAlert } from "./formBits";
import { bareHost, cleanHost, deriveRemoteFlow, isTailscaleHost, resolveApkReleaseUrl, asCheckCode } from "./remoteAccess";
import { RemotePairingDialog } from "./RemotePairingDialog";
import { SettingRow, SettingSection } from "./SettingRow";
import { TailscaleChecklist } from "./TailscaleChecklist";

const DEFAULT_PORT = 3723;
const CARD = "divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5";

interface CheckState {
  key: string;
  checking: boolean;
  result: RemoteCheckResponse | null;
  error: string | null;
}

/** Settings → Remote access. `active`: the page is on screen; nothing is polled otherwise. */
export function RemoteAccessPanel({ active, onToast }: { active: boolean; onToast: ToastFn }) {
  const t = useT();
  const tr = t.settings.remote;
  const td = tr.devices;
  const tc = tr.check;
  const ta = tr.apk;
  const [status, setStatus] = useState<RemoteStatusResponse | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [tailscale, setTailscale] = useState<RemoteTailscaleResponse | null>(null);
  const [desktopRepo, setDesktopRepo] = useState<string | null>(null);
  // null: not edited, so the fields follow the saved (or detected) values.
  const [hostDraft, setHostDraft] = useState<string | null>(null);
  const [portDraft, setPortDraft] = useState<string | null>(null);
  const [fieldError, setFieldError] = useState<{ field: "host" | "port"; text: string } | null>(null);
  const [serveError, setServeError] = useState<string | null>(null);
  const [serveActionUrl, setServeActionUrl] = useState<string | null>(null);
  const [checkState, setCheckState] = useState<CheckState | null>(null);
  const [checkNonce, setCheckNonce] = useState(0);
  const [offlineOpen, setOfflineOpen] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [pairing, setPairing] = useState(false);
  const { copied: cmdCopied, copy: copyCmd } = useCopyFeedback();
  const { confirm, dialog: confirmDialog } = useConfirm();
  // A shortcut can close the settings under the dialog; it must not come back with them.
  if (pairing && !active) setPairing(false);

  const config = status?.config;
  const savedHost = config?.allowed_hosts[0] ?? "";
  const hostText = hostDraft ?? (savedHost || (tailscale?.host ?? ""));
  const address = cleanHost(hostText);
  const portText = portDraft ?? String(config?.port ?? DEFAULT_PORT);
  const enabled = Boolean(config?.enabled) && !status?.config_error;
  const listening = enabled && Boolean(status?.listener.listening) && status?.listener.port === config?.port;
  const listenerError = enabled && !listening && Boolean(status?.listener.error);
  const problem = status?.config_error ?? (listenerError && config ? tr.portUnavailable(config.port) : null);
  const dirty = enabled && (address !== savedHost || portText.trim() !== String(config?.port));
  const showPort = config?.port !== DEFAULT_PORT || Boolean(problem) || portDraft !== null || fieldError?.field === "port";
  const showTailscale = Boolean(status) && (!address || isTailscaleHost(address));
  // The computer was renamed in Tailscale, or the address has a typo: a phone cannot reach the old name.
  const tailnetHost = tailscale?.state === "running" ? tailscale.host : undefined;
  const renamedTo = tailnetHost && isTailscaleHost(address) && bareHost(address) !== tailnetHost ? tailnetHost : null;

  const checkKey = `${savedHost}:${config?.port ?? DEFAULT_PORT}:${tailscale?.serving ? 1 : 0}:${checkNonce}`;
  const currentCheck = checkState?.key === checkKey ? checkState : null;
  const flow = deriveRemoteFlow({
    enabled,
    listening,
    address,
    dirty,
    showTailscale,
    tailscale,
    renamedTo,
    check: currentCheck?.result ?? null,
    checking: Boolean(currentCheck?.checking),
  });
  const apkReleaseUrl = resolveApkReleaseUrl(status?.apk_release_url, desktopRepo);

  // Paused during a change, so an older answer cannot undo it; the pairing dialog polls for itself.
  const polling = active && !pairing && busy === null;
  const statusEvery = enabled && !listening ? 2000 : 5000;
  // Each check starts a process, hence the slower pace.
  const tailscaleEvery = flow.tailscaleReady ? 60_000 : 10_000;
  usePolling(async (signal) => {
    try {
      const next = await fetchRemoteStatus(signal);
      if (!signal.aborted) { setStatus(next); setLoadError(null); }
    } catch (err) { if (!signal.aborted) setLoadError(errMsg(err, tr.loadFailed)); }
  }, polling ? statusEvery : null);
  usePolling(async (signal) => {
    try {
      const next = await fetchRemoteTailscale(signal);
      if (!signal.aborted) setTailscale(next);
    } catch { if (!signal.aborted) setTailscale(null); }
  }, polling && showTailscale ? tailscaleEvery : null, config?.port);
  usePolling(async (signal) => {
    const info = await window.zenoDesktop?.getInfo();
    if (!signal.aborted && info?.releaseRepo) setDesktopRepo(info.releaseRepo);
  }, active && Boolean(window.zenoDesktop) && desktopRepo === null ? "once" : null);
  usePolling(async (signal) => {
    setCheckState({ key: checkKey, checking: true, result: null, error: null });
    try {
      const res = await checkRemoteConnectivity(signal);
      if (!signal.aborted) setCheckState({ key: checkKey, checking: false, result: res, error: null });
    } catch (err) {
      if (!signal.aborted) setCheckState({ key: checkKey, checking: false, result: null, error: errMsg(err, tc.failed) });
    }
  }, polling && flow.canRunCheck ? "once" : null, checkKey);

  async function apply(on: boolean): Promise<boolean> {
    if (!config) return false;
    setBusy("config"); setFieldError(null); setServeError(null); setServeActionUrl(null);
    try {
      // Switching off leaves an unfinished edit out: it may not even be valid.
      setStatus(await saveRemoteConfig(on
        ? { enabled: true, port: Number(portText) || 0, allowed_hosts: [address, ...config.allowed_hosts.slice(1)] }
        : { ...config, enabled: false }));
      if (on) { setHostDraft(null); setPortDraft(null); setCheckNonce((n) => n + 1); }
      return true;
    } catch (err) {
      if (err instanceof ApiError && err.status === 400) setFieldError({ field: err.code?.startsWith("remote_port") ? "port" : "host", text: err.message });
      else onToast(errMsg(err, tr.saveFailed));
      return false;
    } finally { setBusy(null); }
  }

  async function runOneClickSetup() {
    if (!config) return;
    setBusy("serve"); setFieldError(null); setServeError(null); setServeActionUrl(null);
    try {
      if (!enabled || dirty) {
        const nextStatus = await saveRemoteConfig({
          enabled: true,
          port: Number(portText) || 0,
          allowed_hosts: [address, ...config.allowed_hosts.slice(1)],
        });
        setStatus(nextStatus);
        setHostDraft(null);
        setPortDraft(null);
      }
      if (!tailscale?.serving) {
        const res = await enableRemoteTailscaleServe();
        setTailscale(res.tailscale);
        if (!res.ok) {
          setServeError(res.error || tr.tailscale.serveFailed);
          setServeActionUrl(res.action_url ?? null);
          return;
        }
        onToast(tr.tailscale.serveDone);
      }
      setCheckNonce((n) => n + 1);
    } catch (err) {
      if (err instanceof ApiError && err.status === 400) {
        setFieldError({ field: err.code?.startsWith("remote_port") ? "port" : "host", text: err.message });
      } else {
        setServeError(errMsg(err, tr.tailscale.serveFailed));
      }
    } finally {
      setBusy(null);
    }
  }

  async function revoke(device: RemoteDevice) {
    if (!(await confirm({ title: td.revokeTitle(device.name), description: td.revokeDesc, confirmText: td.revoke, tone: "danger" }))) return;
    setBusy(device.id);
    try {
      await revokeRemoteDevice(device.id);
      setStatus((cur) => cur && { ...cur, devices: cur.devices.filter((d) => d.id !== device.id) });
    } catch (err) { onToast(errMsg(err, td.revokeFailed)); }
    finally { setBusy(null); }
  }

  if (!status || !config) return loadError ? <ErrorAlert>{loadError}</ErrorAlert> : <Skeleton className="h-32 w-full rounded-xl" />;

  const failedCode = !currentCheck?.checking && currentCheck?.result && !currentCheck.result.reachable ? asCheckCode(currentCheck.result.code) : null;
  const checkFailureText = failedCode
    ? tc.reasons[failedCode]
    : (currentCheck?.result?.error || currentCheck?.error || tc.failed);

  return (
    <div className="space-y-6">
      <div className={CARD}>
        <SettingRow label={tr.enableLabel} hint={tr.enableHint}>
          <div className="flex items-center gap-2">
            {enabled && !listening && !listenerError && <span role="status" className="text-xs text-stone-500">{tr.starting}</span>}
            <Switch checked={enabled} disabled={busy !== null || (!enabled && !address)} onCheckedChange={(on) => void apply(on)} aria-label={tr.enableLabel} />
          </div>
        </SettingRow>
        {problem && <div className="py-3.5"><ErrorAlert>{problem}</ErrorAlert></div>}

        <SettingRow label={tr.addressLabel} hint={address ? undefined : tr.addressNeeded}>
          <div className="w-52 sm:w-80">
            <Input
              value={hostText} placeholder="my-computer.example.ts.net" disabled={busy !== null} spellCheck={false} autoCapitalize="none" autoComplete="off"
              error={fieldError?.field === "host"} aria-invalid={fieldError?.field === "host" || undefined} aria-label={tr.addressLabel}
              onChange={(e) => { setHostDraft(e.target.value); setFieldError(null); }}
            />
            {fieldError?.field === "host" && <FieldError message={fieldError.text} className="mt-1" />}
          </div>
        </SettingRow>
        {renamedTo && (
          <div role="status" className="flex flex-wrap items-center justify-between gap-2 py-3.5 text-xs text-amber-800 last:pb-0">
            <span className="min-w-0 break-all">{tr.renamed(renamedTo)}</span>
            <Button variant="secondary" size="xs" disabled={busy !== null} onClick={() => { setHostDraft(renamedTo); setFieldError(null); }}>{tr.useAddress}</Button>
          </div>
        )}
        {showPort && (
          <SettingRow label={tr.portLabel}>
            <div className="w-52 sm:w-80">
              <Input
                value={portText} inputMode="numeric" disabled={busy !== null} className="tabular-nums"
                error={fieldError?.field === "port"} aria-invalid={fieldError?.field === "port" || undefined} aria-label={tr.portLabel}
                onChange={(e) => { setPortDraft(e.target.value); setFieldError(null); }}
              />
              {fieldError?.field === "port" && <FieldError message={fieldError.text} className="mt-1" />}
            </div>
          </SettingRow>
        )}
        {dirty && (
          <div className="flex items-center justify-end gap-2 py-3.5 last:pb-0">
            <Button variant="ghost" size="sm" disabled={busy !== null} onClick={() => { setHostDraft(null); setPortDraft(null); setFieldError(null); }}>
              <RotateCcw className="h-3.5 w-3.5" />{tr.revert}
            </Button>
            <Button variant="primary" size="sm" loading={busy === "config"} disabled={busy !== null || !address} onClick={() => void apply(true)}>
              <Save className="h-3.5 w-3.5" />{t.common.save}
            </Button>
          </div>
        )}
        {showTailscale && tailscale && !renamedTo && (
          <TailscaleChecklist
            tailscale={tailscale}
            oneClickKind={flow.oneClickKind}
            configuring={busy === "serve"}
            disabled={busy !== null}
            serveError={serveError}
            serveActionUrl={serveActionUrl}
            onOneClick={() => void runOneClickSetup()}
          />
        )}
        {flow.canRunCheck && (
          <div className="space-y-2 py-3.5 last:pb-0">
            {currentCheck?.checking || !currentCheck ? (
              <div role="status" className="flex items-center gap-2 text-xs text-stone-600">
                <RunningSpinner size="sm" label={tc.checking} />
                <span>{tc.checking}</span>
              </div>
            ) : currentCheck.result?.ok && currentCheck.result.reachable ? (
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="min-w-0 space-y-0.5">
                  <div className="flex items-center gap-2 text-xs text-stone-900">
                    <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-emerald-600" aria-hidden="true" />
                    <span>{tc.ok}</span>
                  </div>
                  {currentCheck.result.via === "tailscale_ip" && (
                    <p className="pl-5.5 text-xs text-stone-500">{tc.okViaTailscaleIp}</p>
                  )}
                </div>
                <Button variant="ghost" size="xs" disabled={busy !== null} onClick={() => setCheckNonce((n) => n + 1)}>
                  <RefreshCw className="h-3 w-3" />{tc.recheck}
                </Button>
              </div>
            ) : (
              <div role="alert" className="space-y-2 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2.5 text-xs leading-relaxed text-amber-900">
                <div className="flex items-start gap-2">
                  <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" aria-hidden="true" />
                  <div className="min-w-0 space-y-0.5">
                    <p>{checkFailureText}</p>
                    <p className="text-amber-800/80">{tc.blockedHint}</p>
                  </div>
                </div>
                <div className="flex flex-wrap items-center gap-2 pl-5.5">
                  {flow.nextCheckAction === "enable_serve" && (
                    <Button variant="primary" size="xs" loading={busy === "serve"} disabled={busy !== null} onClick={() => void runOneClickSetup()}>
                      <Zap className="h-3 w-3" />{tr.tailscale.oneClickServe}
                    </Button>
                  )}
                  <Button variant="secondary" size="xs" disabled={busy !== null} onClick={() => setCheckNonce((n) => n + 1)}>
                    <RefreshCw className="h-3 w-3" />{tc.recheck}
                  </Button>
                </div>
              </div>
            )}
          </div>
        )}
      </div>

      <SettingSection
        icon={<Smartphone className="h-4 w-4" />} title={td.title}
        action={(
          <Button variant="secondary" size="sm" disabled={!flow.canPair || busy !== null || Boolean(status.devices_error)} onClick={() => setPairing(true)}>
            <Plus className="h-3.5 w-3.5" />{td.add}
          </Button>
        )}
      >
        {status.devices_error ? <ErrorAlert>{status.devices_error}</ErrorAlert> : (
          <div className={CARD}>
            {status.devices.length === 0 && (
              <div className="space-y-3">
                <p className="text-xs text-stone-500">{enabled ? td.empty : td.emptyOff}</p>
                <div className="space-y-2.5 rounded-lg border border-border-subtle bg-subtle/60 p-3">
                  <div className="space-y-0.5">
                    <p className="text-xs font-medium text-stone-900">{ta.title}</p>
                    <p className="text-xs leading-relaxed text-stone-600">{ta.desc}</p>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    {apkReleaseUrl && (
                      <a
                        href={apkReleaseUrl}
                        target="_blank"
                        rel="noopener noreferrer"
                        className="inline-flex h-7 items-center gap-1.5 rounded-md border border-border-default bg-white px-2.5 text-xs font-medium text-stone-800 transition-colors hover:bg-stone-50"
                      >
                        <Download className="h-3 w-3" aria-hidden="true" />
                        {ta.download}
                        <ExternalLink className="h-3 w-3 text-stone-400" aria-hidden="true" />
                      </a>
                    )}
                    {apkReleaseUrl && (
                      <Button variant="ghost" size="xs" onClick={() => setOfflineOpen((v) => !v)}>
                        <ChevronDown className={`h-3 w-3 transition-transform ${offlineOpen ? "rotate-180" : ""}`} />
                        {ta.offlineToggle}
                      </Button>
                    )}
                  </div>
                  {apkReleaseUrl ? (
                    <Collapsible open={offlineOpen} mountOnFirstOpen>
                      <div className="space-y-1.5 pt-1">
                        <p className="text-xs leading-relaxed text-stone-500">{ta.offlineHint}</p>
                        <div className="flex items-center gap-2 rounded-lg border border-border-subtle bg-white py-1 pr-1 pl-3">
                          <code className="min-w-0 flex-1 font-mono text-xs break-all text-stone-800">{ta.buildCommand}</code>
                          <Tooltip content={cmdCopied ? ta.copied : ta.copyCmd}>
                            <Button variant="ghost" size="icon-xs" onClick={() => copyCmd(ta.buildCommand)} aria-label={ta.copyCmd}><CopyIcon copied={cmdCopied} /></Button>
                          </Tooltip>
                        </div>
                      </div>
                    </Collapsible>
                  ) : (
                    <div className="space-y-1.5">
                      <p className="text-xs leading-relaxed text-stone-500">{ta.offlineHint}</p>
                      <div className="flex items-center gap-2 rounded-lg border border-border-subtle bg-white py-1 pr-1 pl-3">
                        <code className="min-w-0 flex-1 font-mono text-xs break-all text-stone-800">{ta.buildCommand}</code>
                        <Tooltip content={cmdCopied ? ta.copied : ta.copyCmd}>
                          <Button variant="ghost" size="icon-xs" onClick={() => copyCmd(ta.buildCommand)} aria-label={ta.copyCmd}><CopyIcon copied={cmdCopied} /></Button>
                        </Tooltip>
                      </div>
                    </div>
                  )}
                </div>
              </div>
            )}
            {status.devices.map((d) => (
              <div key={d.id} className="flex items-center justify-between gap-3 py-3.5 first:pt-0 last:pb-0">
                <div className="min-w-0 flex-1 space-y-0.5">
                  <div className="flex items-center gap-2">
                    <span className="truncate text-sm font-medium text-stone-900" title={d.name}>{d.name}</span>
                    {d.expired && <Badge tone="warn">{td.expired}</Badge>}
                  </div>
                  <p className="text-xs text-stone-500">{joinList(d.scopes.map((s) => td.scopes[s]))}</p>
                  <p className="text-xs text-stone-400">{td.lastUsed(formatRelative(d.last_used_at))} · {td.added(formatRelative(d.created_at))}</p>
                </div>
                <Button variant="secondary" size="xs" loading={busy === d.id} disabled={busy !== null} onClick={() => void revoke(d)} aria-label={td.revokeAria(d.name)}>{td.revoke}</Button>
              </div>
            ))}
          </div>
        )}
      </SettingSection>

      {pairing && active && (
        <RemotePairingDialog
          devices={status.devices} onStatus={setStatus} onClose={() => setPairing(false)}
          onPaired={(name) => { setPairing(false); onToast(tr.pairing.paired(name)); }}
        />
      )}
      {confirmDialog}
    </div>
  );
}
