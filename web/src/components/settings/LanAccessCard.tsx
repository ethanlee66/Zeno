import { useState } from "react";
import { CheckCircle2, Save, Wifi } from "lucide-react";
import { ApiError, resetRemoteLanKey, saveRemoteConfig } from "../../api";
import { useT } from "../../i18n";
import type { RemoteConfig, RemoteLanConfig, RemoteLanStatus, RemoteStatusResponse } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { FieldError } from "../FormBits";
import { Button, Checkbox, Dialog, DialogContent, DialogDescription, DialogTitle, Input, Select, Switch } from "../ui";
import { ErrorAlert } from "./formBits";
import { isLanReady } from "./remoteAccess";
import { SettingRow, SettingSection } from "./SettingRow";

const DEFAULT_LAN_PORT = 3724;

/** Direct connections in the same Wi-Fi. `run`: one change at a time, with the rest of the page paused. */
export function LanAccessCard({ config, on, status, busy, run, onStatus, onToast }: {
  config: RemoteConfig; on: boolean; status: RemoteLanStatus; busy: string | null;
  run: (name: string, change: () => Promise<void>) => Promise<void>; onStatus: (next: RemoteStatusResponse) => void; onToast: ToastFn;
}) {
  const t = useT();
  const tr = t.settings.remote;
  const tl = tr.lan;
  const { lan } = config;
  const [portDraft, setPortDraft] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [resetting, setResetting] = useState(false);
  const [revoke, setRevoke] = useState(false);

  const ready = on && isLanReady(lan, status);
  const failed = on && !status.listening && Boolean(status.error);
  const keyBroken = status.fingerprint === undefined;
  const portText = portDraft ?? String(lan.port);
  const showPort = lan.port !== DEFAULT_LAN_PORT || portDraft !== null || error !== null || (failed && !keyBroken);
  const showAddress = on && (status.candidates.length > 1 || Boolean(lan.host));
  const auto = { value: "", label: tl.auto };
  const addresses = [auto, ...status.candidates.map((c) => ({ value: c.ip, label: c.ip, description: c.is_virtual ? tl.virtual(c.interface) : c.interface }))];
  if (lan.host && !addresses.some((a) => a.value === lan.host)) addresses.push({ value: lan.host, label: lan.host });

  const save = (change: Partial<RemoteLanConfig>) => run("lan", async () => {
    setError(null);
    try {
      onStatus(await saveRemoteConfig({ ...config, lan: { ...lan, ...change } }));
      setPortDraft(null);
    } catch (err) {
      if (err instanceof ApiError && err.status === 400) setError(err.message);
      else onToast(errMsg(err, tr.saveFailed));
    }
  });
  const reset = () => run("lan-reset", async () => {
    try {
      onStatus(await resetRemoteLanKey(revoke));
      setResetting(false);
      onToast(tl.resetDone);
    } catch (err) { onToast(errMsg(err, tl.resetFailed)); }
  });

  return (
    <SettingSection icon={<Wifi className="h-4 w-4" />} title={tl.title}>
      <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
        <SettingRow label={tl.enableLabel} hint={tl.enableHint}>
          <div className="flex items-center gap-2">
            {on && !status.listening && !failed && <span role="status" className="text-xs text-stone-500">{tr.starting}</span>}
            <Switch checked={on} disabled={busy !== null} onCheckedChange={(enabled) => void save({ enabled })} aria-label={tl.enableLabel} />
          </div>
        </SettingRow>
        {failed && <div className="py-3.5"><ErrorAlert>{keyBroken ? tl.keyBroken : tr.portUnavailable(lan.port)}</ErrorAlert></div>}
        {showPort && (
          <SettingRow label={tr.portLabel}>
            <div className="w-52 sm:w-80">
              <div className="flex items-center gap-2">
                <Input
                  value={portText} inputMode="numeric" disabled={busy !== null} className="tabular-nums"
                  error={error !== null} aria-invalid={error !== null || undefined} aria-label={tr.portLabel}
                  onChange={(e) => { setPortDraft(e.target.value); setError(null); }}
                />
                {portText.trim() !== String(lan.port) && (
                  <Button variant="primary" size="sm" loading={busy === "lan"} disabled={busy !== null} onClick={() => void save({ port: Number(portText) || 0 })}>
                    <Save className="h-3.5 w-3.5" />{t.common.save}
                  </Button>
                )}
              </div>
              <FieldError message={error} className="mt-1" />
            </div>
          </SettingRow>
        )}
        {showAddress && (
          <SettingRow label={tl.addressLabel}>
            <Select
              value={lan.host} onValueChange={(host) => void save({ host })} options={addresses} size="md"
              disabled={busy !== null} aria-label={tl.addressLabel} triggerClassName="w-52 sm:w-80"
            />
          </SettingRow>
        )}
        {on && status.listening && !status.address && <p role="status" className="py-3.5 text-xs text-amber-800">{lan.host ? tl.addressGone(lan.host) : tl.noAddress}</p>}
        {ready && (
          <div className="flex items-start gap-2 py-3.5 text-xs text-stone-900">
            <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-600" aria-hidden="true" />
            <div className="min-w-0 space-y-0.5">
              <p>{tl.ready(status.address ?? "")}</p>
              <p className="text-stone-500">{tl.firewall}</p>
            </div>
          </div>
        )}
        {on && (status.fingerprint || keyBroken) && (
          <SettingRow label={tl.certificate} hint={status.fingerprint ?? undefined}>
            <Button variant="secondary" size="xs" disabled={busy !== null} onClick={() => { setRevoke(false); setResetting(true); }}>{tl.reset}</Button>
          </SettingRow>
        )}
      </div>

      {resetting && (
        <Dialog open onOpenChange={(open) => { if (!open && busy === null) setResetting(false); }}>
          <DialogContent className="z-[60] max-w-sm p-5" overlayClassName="z-[60]">
            <DialogTitle className="text-base font-semibold text-stone-900">{tl.resetTitle}</DialogTitle>
            <DialogDescription className="mt-2 text-xs leading-relaxed text-stone-600">{tl.resetDesc}</DialogDescription>
            <label className="mt-4 flex cursor-pointer items-start gap-2.5 text-xs text-stone-700">
              <Checkbox checked={revoke} onCheckedChange={setRevoke} disabled={busy !== null} aria-label={tl.resetRevoke} className="mt-0.5" />
              <span>{tl.resetRevoke}</span>
            </label>
            <div className="mt-5 flex justify-end gap-2">
              <Button variant="secondary" size="sm" disabled={busy !== null} onClick={() => setResetting(false)}>{t.common.cancel}</Button>
              <Button variant="danger" size="sm" loading={busy === "lan-reset"} disabled={busy !== null} onClick={() => void reset()}>{tl.reset}</Button>
            </div>
          </DialogContent>
        </Dialog>
      )}
    </SettingSection>
  );
}
