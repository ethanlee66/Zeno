import { useCallback, useMemo, useRef, useState } from "react";
import { ChevronDown } from "lucide-react";
import { encode } from "uqr";
import { cancelRemotePairing, createRemotePairing, fetchRemoteStatus } from "../../api";
import { useT } from "../../i18n";
import { joinList } from "../../i18n/format";
import type { RemoteDevice, RemoteScope, RemoteStatusResponse } from "../../types";
import { errMsg } from "../../utils/common";
import { usePolling } from "../../utils/usePolling";
import { FieldError } from "../FormBits";
import { Button, Collapsible, Dialog, DialogContent, DialogDescription, DialogTitle, RunningSpinner, Switch } from "../ui";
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

/** `uri` holds the one-time secret: it lives in this state only and goes when the code expires, scopes change or the dialog closes. */
interface Offer { n: number; uri: string | null; secondsLeft: number }

/** Opens straight to a default-scope QR code; scopes are folded below and changing them voids the old code and regenerates. */
export function RemotePairingDialog({ devices, onStatus, onPaired, onClose }: {
  devices: RemoteDevice[]; onStatus: (status: RemoteStatusResponse) => void; onPaired: (name: string) => void; onClose: () => void;
}) {
  const t = useT();
  const tp = t.settings.remote.pairing;
  const scopeNames = t.settings.remote.devices.scopes;
  const [operate, setOperate] = useState(true);
  const [approve, setApprove] = useState(true);
  const [scopesOpen, setScopesOpen] = useState(false);
  const [offer, setOffer] = useState<Offer | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const devicesRef = useRef(devices);
  devicesRef.current = devices;
  const known = useRef(new Set<string>());
  const mounted = useRef(false);
  const pending = useRef(false);
  const seq = useRef(0);

  const generate = useCallback(async (nextOperate: boolean, nextApprove: boolean) => {
    const mySeq = ++seq.current;
    const scopes: RemoteScope[] = ["read", ...(nextOperate ? ["operate" as const] : []), ...(nextApprove ? ["approve" as const] : [])];
    known.current = new Set(devicesRef.current.map((d) => d.id));
    setBusy(true);
    setError(null);
    // Immediately hide the previous QR code so it cannot be scanned while the replacement is in flight.
    setOffer((cur) => (cur ? { ...cur, uri: null } : null));
    try {
      const res = await createRemotePairing(scopes);
      if (!mounted.current || seq.current !== mySeq) {
        if (!mounted.current) void cancelRemotePairing().catch(() => {});
        return;
      }
      pending.current = true;
      setOffer({ n: mySeq, uri: res.pair_uri, secondsLeft: res.expires_in_seconds });
    } catch (err) {
      if (!mounted.current || seq.current !== mySeq) return;
      if (pending.current) {
        pending.current = false;
        void cancelRemotePairing().catch(() => {});
      }
      setError(errMsg(err, tp.generateFailed));
    } finally {
      if (mounted.current && seq.current === mySeq) setBusy(false);
    }
  }, [tp.generateFailed]);

  // On the content element, so Esc, the backdrop, the button and leaving the settings page all void the open code.
  const lifetime = useCallback((el: HTMLDivElement | null) => {
    if (!el) return;
    mounted.current = true;
    void generate(true, true);
    return () => {
      mounted.current = false;
      seq.current++;
      if (pending.current) void cancelRemotePairing().catch(() => {});
      pending.current = false;
    };
  }, [generate]);

  usePolling(async (signal) => {
    const status = await fetchRemoteStatus(signal);
    if (signal.aborted) return;
    onStatus(status);
    if (!offer || !offer.uri || status.devices_error) return;
    const added = status.devices.find((d) => !known.current.has(d.id));
    if (added) { pending.current = false; onPaired(added.name); return; }
    // Goes on after expiry: a phone may have used the code just before its record shows up.
    const left = status.pairing?.expires_in_seconds;
    setOffer((cur) => {
      if (cur?.n !== offer.n) return cur;
      return left === undefined ? { ...cur, uri: null } : { ...cur, secondsLeft: left };
    });
  }, offer?.uri ? 2000 : null, offer?.n ?? 0);

  function updateScopes(nextOperate: boolean, nextApprove: boolean) {
    setOperate(nextOperate);
    setApprove(nextApprove);
    void generate(nextOperate, nextApprove);
  }

  const activeScopes: RemoteScope[] = ["read", ...(operate ? ["operate" as const] : []), ...(approve ? ["approve" as const] : [])];

  return (
    <Dialog open onOpenChange={(next) => { if (!next) onClose(); }}>
      <DialogContent className="z-[60] max-w-sm p-5" overlayClassName="z-[60]">
        <div ref={lifetime}>
          <DialogTitle className="text-base font-semibold text-stone-900">{tp.title}</DialogTitle>
          <DialogDescription className="sr-only">{tp.scan}</DialogDescription>

          <div className="mt-4 flex flex-col items-center gap-3 text-center">
            <div className="flex size-64 max-w-full flex-col items-center justify-center gap-3 rounded-lg border border-border-default">
              {busy ? (
                <div role="status" className="flex flex-col items-center gap-2 text-xs text-stone-500">
                  <RunningSpinner size="md" label={tp.generating} />
                  <span>{tp.generating}</span>
                </div>
              ) : offer?.uri ? (
                <QrCode text={offer.uri} label={tp.qrAria} />
              ) : (
                <>
                  <p role="status" className="text-sm text-stone-600">{error ? tp.generateFailed : tp.expired}</p>
                  <Button variant="primary" size="sm" loading={busy} onClick={() => void generate(operate, approve)}>{tp.regenerate}</Button>
                </>
              )}
            </div>
            {!busy && offer?.uri && (
              <div className="space-y-0.5">
                <p className="text-sm text-stone-900">{tp.scan}</p>
                <p className="text-xs tabular-nums text-stone-500">
                  {offer.secondsLeft >= 60 ? tp.minutesLeft(Math.ceil(offer.secondsLeft / 60)) : tp.secondsLeft(offer.secondsLeft)}
                </p>
              </div>
            )}
          </div>

          <div className="mt-4 rounded-lg border border-border-subtle bg-subtle/50 px-3 py-2">
            <button
              type="button"
              onClick={() => setScopesOpen((v) => !v)}
              aria-expanded={scopesOpen}
              className="flex w-full items-center justify-between gap-2 text-left text-xs text-stone-700"
            >
              <span className="min-w-0 truncate">{tp.scopesSummary(joinList(activeScopes.map((s) => scopeNames[s])))}</span>
              <span className="inline-flex shrink-0 items-center gap-1 text-stone-500">
                {scopesOpen ? tp.hideScopes : tp.adjustScopes}
                <ChevronDown className={`h-3.5 w-3.5 transition-transform ${scopesOpen ? "rotate-180" : ""}`} aria-hidden="true" />
              </span>
            </button>
            <Collapsible open={scopesOpen}>
              <div className="mt-2 divide-y divide-border-subtle border-t border-border-subtle pt-1">
                <p className="py-2 text-xs text-stone-500">{tp.scopeChangedHint}</p>
                <SettingRow label={scopeNames.read}><span className="text-xs text-stone-500">{tp.always}</span></SettingRow>
                <SettingRow label={scopeNames.operate} hint={tp.operateHint}>
                  <Switch checked={operate} onCheckedChange={(v) => updateScopes(v, approve)} disabled={busy} aria-label={scopeNames.operate} />
                </SettingRow>
                <SettingRow label={scopeNames.approve}>
                  <Switch checked={approve} onCheckedChange={(v) => updateScopes(operate, v)} disabled={busy} aria-label={scopeNames.approve} />
                </SettingRow>
              </div>
            </Collapsible>
          </div>

          <FieldError message={error} className="mt-3" />
          <div className="mt-5 flex justify-end gap-2">
            <Button variant="secondary" size="md" onClick={onClose}>{t.common.close}</Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
