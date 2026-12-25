import { useState } from "react";
import { Plus, RotateCcw, Save, Smartphone } from "lucide-react";
import { ApiError, fetchRemoteStatus, fetchRemoteTailscale, revokeRemoteDevice, saveRemoteConfig } from "../../api";
import { useT } from "../../i18n";
import { formatRelative, joinList } from "../../i18n/format";
import type { RemoteDevice, RemoteStatusResponse, RemoteTailscaleResponse } from "../../types";
import { errMsg } from "../../utils/common";
import { usePolling } from "../../utils/usePolling";
import type { ToastFn } from "../../utils/useTodoActions";
import { FieldError } from "../FormBits";
import { Badge, Button, Input, Skeleton, Switch, useConfirm } from "../ui";
import { ErrorAlert } from "./formBits";
import { RemotePairingDialog } from "./RemotePairingDialog";
import { SettingRow, SettingSection } from "./SettingRow";
import { TailscaleChecklist } from "./TailscaleChecklist";

const DEFAULT_PORT = 3723;
const CARD = "divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5";

/** The host name out of what was typed or pasted (`https://pc.example.ts.net/` → `pc.example.ts.net`). */
const cleanHost = (raw: string) => raw.trim().replace(/^https:\/\//i, "").replace(/\/$/, "");
/** Without case, the default port or a trailing dot, as Tailscale reports it. */
const bareHost = (host: string) => host.toLowerCase().replace(/:443$/, "").replace(/\.$/, "");
const isTailscaleHost = (host: string) => /\.ts\.net\.?(:\d+)?$/i.test(host);

/** Settings → Remote access. `active`: the page is on screen; nothing is polled otherwise. */
export function RemoteAccessPanel({ active, onToast }: { active: boolean; onToast: ToastFn }) {
  const t = useT();
  const tr = t.settings.remote;
  const td = tr.devices;
  const [status, setStatus] = useState<RemoteStatusResponse | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [tailscale, setTailscale] = useState<RemoteTailscaleResponse | null>(null);
  // null: not edited, so the fields follow the saved (or detected) values.
  const [hostDraft, setHostDraft] = useState<string | null>(null);
  const [portDraft, setPortDraft] = useState<string | null>(null);
  const [fieldError, setFieldError] = useState<{ field: "host" | "port"; text: string } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [pairing, setPairing] = useState(false);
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
  const tailscaleReady = tailscale?.state === "running" && tailscale.serving;

  // Paused during a change, so an older answer cannot undo it; the pairing dialog polls for itself.
  const polling = active && !pairing && busy === null;
  const statusEvery = enabled && !listening ? 2000 : 5000;
  // Each check starts a process, hence the slower pace.
  const tailscaleEvery = tailscaleReady ? 60_000 : 10_000;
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

  async function apply(on: boolean) {
    if (!config) return;
    setBusy("config"); setFieldError(null);
    try {
      // Switching off leaves an unfinished edit out: it may not even be valid.
      setStatus(await saveRemoteConfig(on
        ? { enabled: true, port: Number(portText) || 0, allowed_hosts: [address, ...config.allowed_hosts.slice(1)] }
        : { ...config, enabled: false }));
      if (on) { setHostDraft(null); setPortDraft(null); }
    } catch (err) {
      if (err instanceof ApiError && err.status === 400) setFieldError({ field: err.code?.startsWith("remote_port") ? "port" : "host", text: err.message });
      else onToast(errMsg(err, tr.saveFailed));
    } finally { setBusy(null); }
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
              value={hostText} placeholder="my-computer.example.ts.net" disabled={busy === "config"} spellCheck={false} autoCapitalize="none" autoComplete="off"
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
                value={portText} inputMode="numeric" disabled={busy === "config"} className="tabular-nums"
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
        {showTailscale && tailscale && !renamedTo && <TailscaleChecklist tailscale={tailscale} />}
      </div>

      <SettingSection
        icon={<Smartphone className="h-4 w-4" />} title={td.title}
        action={(
          <Button variant="secondary" size="sm" disabled={!listening || busy !== null || Boolean(status.devices_error)} onClick={() => setPairing(true)}>
            <Plus className="h-3.5 w-3.5" />{td.add}
          </Button>
        )}
      >
        {status.devices_error ? <ErrorAlert>{status.devices_error}</ErrorAlert> : (
          <div className={CARD}>
            {status.devices.length === 0 && <p className="text-xs text-stone-500">{enabled ? td.empty : td.emptyOff}</p>}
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
