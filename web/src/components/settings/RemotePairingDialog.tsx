import { useCallback, useMemo, useRef, useState } from "react";
import { encode } from "uqr";
import { cancelRemotePairing, createRemotePairing, fetchRemoteStatus } from "../../api";
import { useT } from "../../i18n";
import type { RemoteDevice, RemoteScope, RemoteStatusResponse } from "../../types";
import { errMsg } from "../../utils/common";
import { usePolling } from "../../utils/usePolling";
import { FieldError } from "../FormBits";
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, Switch } from "../ui";
import { SettingRow } from "./SettingRow";

/** Literal black on white with the 4-module quiet zone, so it scans in dark mode too. */
function QrCode({ text, label }: { text: string; label: string }) {
  const { size, path } = useMemo(() => {
    const qr = encode(text, { ecc: "M", border: 4 });
    const cells = qr.data.flatMap((row, y) => row.map((dark, x) => (dark ? `M${x} ${y}h1v1h-1z` : "")));
    return { size: qr.size, path: cells.join("") };
  }, [text]);
  return (
    <svg role="img" aria-label={label} viewBox={`0 0 ${size} ${size}`} shapeRendering="crispEdges" className="size-full rounded-lg">
      <rect width={size} height={size} fill="#ffffff" />
      <path d={path} fill="#000000" />
    </svg>
  );
}

/** `uri` holds the one-time secret: it lives in this state only and goes when the code expires or the dialog closes. */
interface Offer { n: number; uri: string | null; secondsLeft: number }

/** Permissions, then the QR code. Mount it to open; every way of unmounting it voids an open code. */
export function RemotePairingDialog({ devices, onStatus, onPaired, onClose }: {
  devices: RemoteDevice[]; onStatus: (status: RemoteStatusResponse) => void; onPaired: (name: string) => void; onClose: () => void;
}) {
  const t = useT();
  const tp = t.settings.remote.pairing;
  const scopeNames = t.settings.remote.devices.scopes;
  const [operate, setOperate] = useState(true);
  const [approve, setApprove] = useState(true);
  const [offer, setOffer] = useState<Offer | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const known = useRef(new Set<string>());
  const mounted = useRef(false);
  const pending = useRef(false);

  // On the content element, so Esc, the backdrop, the button and leaving the settings page all end here.
  const lifetime = useCallback((el: HTMLDivElement | null) => {
    if (!el) return;
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (pending.current) void cancelRemotePairing().catch(() => {});
      pending.current = false;
    };
  }, []);

  usePolling(async (signal) => {
    const status = await fetchRemoteStatus(signal);
    if (signal.aborted) return;
    onStatus(status);
    if (!offer || status.devices_error) return;
    const added = status.devices.find((d) => !known.current.has(d.id));
    if (added) { pending.current = false; onPaired(added.name); return; }
    // Goes on after expiry: a phone may have used the code just before its record shows up.
    const left = status.pairing?.expires_in_seconds;
    setOffer((cur) => {
      if (cur?.n !== offer.n) return cur;
      return left === undefined ? { ...cur, uri: null } : { ...cur, secondsLeft: left };
    });
  }, 2000, offer?.n ?? 0);

  async function generate() {
    const scopes: RemoteScope[] = ["read", ...(operate ? ["operate" as const] : []), ...(approve ? ["approve" as const] : [])];
    known.current = new Set(devices.map((d) => d.id));
    setBusy(true); setError(null);
    try {
      const res = await createRemotePairing(scopes);
      if (!mounted.current) { void cancelRemotePairing().catch(() => {}); return; }
      pending.current = true;
      setOffer((cur) => ({ n: (cur?.n ?? 0) + 1, uri: res.pair_uri, secondsLeft: res.expires_in_seconds }));
    } catch (err) { setError(errMsg(err, tp.generateFailed)); }
    finally { setBusy(false); }
  }

  return (
    <Dialog open onOpenChange={(next) => { if (!next) onClose(); }}>
      <DialogContent className="z-[60] max-w-sm p-5" overlayClassName="z-[60]">
        <div ref={lifetime}>
          <DialogTitle className="text-base font-semibold text-stone-900">{tp.title}</DialogTitle>
          <DialogDescription className="sr-only">{offer ? tp.scan : t.settings.remote.enableHint}</DialogDescription>
          {!offer ? (
            <div className="mt-4 divide-y divide-border-subtle">
              <SettingRow label={scopeNames.read}><span className="text-xs text-stone-500">{tp.always}</span></SettingRow>
              <SettingRow label={scopeNames.operate} hint={tp.operateHint}>
                <Switch checked={operate} onCheckedChange={setOperate} disabled={busy} aria-label={scopeNames.operate} />
              </SettingRow>
              <SettingRow label={scopeNames.approve}>
                <Switch checked={approve} onCheckedChange={setApprove} disabled={busy} aria-label={scopeNames.approve} />
              </SettingRow>
            </div>
          ) : (
            <div className="mt-4 flex flex-col items-center gap-3 text-center">
              <div className="flex size-64 max-w-full flex-col items-center justify-center gap-3 rounded-lg border border-border-default">
                {offer.uri ? <QrCode text={offer.uri} label={tp.qrAria} /> : (
                  <>
                    <p role="status" className="text-sm text-stone-600">{tp.expired}</p>
                    <Button variant="primary" size="sm" loading={busy} onClick={() => void generate()}>{tp.regenerate}</Button>
                  </>
                )}
              </div>
              {offer.uri && (
                <div className="space-y-0.5">
                  <p className="text-sm text-stone-900">{tp.scan}</p>
                  <p className="text-xs tabular-nums text-stone-500">
                    {offer.secondsLeft >= 60 ? tp.minutesLeft(Math.ceil(offer.secondsLeft / 60)) : tp.secondsLeft(offer.secondsLeft)}
                  </p>
                </div>
              )}
            </div>
          )}
          <FieldError message={error} className="mt-3" />
          <div className="mt-5 flex justify-end gap-2">
            <Button variant="secondary" size="md" onClick={onClose}>{offer ? t.common.close : t.common.cancel}</Button>
            {!offer && <Button variant="primary" size="md" loading={busy} onClick={() => void generate()}>{tp.generate}</Button>}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
