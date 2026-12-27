import { useState } from "react";
import { Globe, Save } from "lucide-react";
import { ApiError, saveRemoteConfig } from "../../api";
import { useT } from "../../i18n";
import type { RemoteConfig, RemoteListenerStatus, RemoteStatusResponse, RemoteTunnelConfig } from "../../types";
import { errMsg, useCopyFeedback } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { FieldError } from "../FormBits";
import { Button, Collapsible, CopyIcon, Input, SegmentedControl, Select, Switch, useConfirm } from "../ui";
import { CommandLine } from "./CommandLine";
import { ErrorAlert } from "./formBits";
import { cleanHost, isListening, PROXY_EXAMPLES, type ProxyKind } from "./remoteAccess";
import { RemoteCheckRow } from "./RemoteCheckRow";
import { SettingRow, SettingSection } from "./SettingRow";
import type { RemoteCheck } from "./useRemoteCheck";

const DEFAULT_TUNNEL_PORT = 3725;

/** Access over a public address. `run`: one change at a time, with the rest of the page paused. */
export function TunnelAccessCard({ config, on, status, check, busy, run, onStatus, onToast }: {
  config: RemoteConfig; on: boolean; status: RemoteListenerStatus; check: RemoteCheck; busy: string | null;
  run: (name: string, change: () => Promise<void>) => Promise<void>; onStatus: (next: RemoteStatusResponse) => void; onToast: ToastFn;
}) {
  const t = useT();
  const tr = t.settings.remote;
  const tn = tr.tunnel;
  const { tunnel } = config;
  // null: not edited, so the fields follow the saved values.
  const [hostDraft, setHostDraft] = useState<string | null>(null);
  const [portDraft, setPortDraft] = useState<string | null>(null);
  const [fieldError, setFieldError] = useState<{ field: "host" | "port"; text: string } | null>(null);
  const { confirm, dialog } = useConfirm();

  const host = cleanHost(hostDraft ?? tunnel.host);
  const portText = portDraft ?? String(tunnel.port);
  const dirty = on && (host !== tunnel.host || portText.trim() !== String(tunnel.port));
  const listening = on && isListening(tunnel, status);
  const failed = on && !listening && Boolean(status.error);
  const showPort = tunnel.port !== DEFAULT_TUNNEL_PORT || portDraft !== null || fieldError?.field === "port" || failed;

  const save = (change: Partial<RemoteTunnelConfig>) => run("tunnel", async () => {
    setFieldError(null);
    try {
      onStatus(await saveRemoteConfig({ ...config, tunnel: { ...tunnel, ...change } }));
      check.again();
      if (change.host !== undefined) { setHostDraft(null); setPortDraft(null); }
    } catch (err) {
      if (err instanceof ApiError && err.status === 400) setFieldError({ field: err.code?.startsWith("remote_tunnel_port") ? "port" : "host", text: err.message });
      else onToast(errMsg(err, tr.saveFailed));
    }
  });
  const edited = { host, port: Number(portText) || 0 };
  async function toggle(enabled: boolean) {
    // Switching off leaves an unfinished edit out: it may not even be valid.
    if (!enabled) return save({ enabled });
    if (await confirm({ title: tn.confirmTitle, description: tn.confirmDesc, confirmText: tn.confirm })) await save({ enabled, ...edited });
  }

  return (
    <SettingSection icon={<Globe className="h-4 w-4" />} title={tn.title}>
      <div className="divide-y divide-border-subtle rounded-xl border border-border-default bg-white px-4 py-3.5">
        <SettingRow label={tn.enableLabel} hint={tn.enableHint}>
          <div className="flex items-center gap-2">
            {on && !listening && !failed && <span role="status" className="text-xs text-stone-500">{tr.starting}</span>}
            <Switch checked={on} disabled={busy !== null || (!on && !host)} onCheckedChange={(enabled) => void toggle(enabled)} aria-label={tn.enableLabel} />
          </div>
        </SettingRow>
        {failed && <div className="py-3.5"><ErrorAlert>{tr.portUnavailable(tunnel.port)}</ErrorAlert></div>}
        <SettingRow label={tn.hostLabel} hint={host ? undefined : tn.hostNeeded}>
          <div className="w-52 sm:w-80">
            <Input
              value={hostDraft ?? tunnel.host} placeholder="zeno.example.com" disabled={busy !== null} spellCheck={false} autoCapitalize="none" autoComplete="off"
              error={fieldError?.field === "host"} aria-invalid={fieldError?.field === "host" || undefined} aria-label={tn.hostLabel}
              onChange={(e) => { setHostDraft(e.target.value); setFieldError(null); }}
            />
            {fieldError?.field === "host" && <FieldError message={fieldError.text} className="mt-1" />}
          </div>
        </SettingRow>
        <SettingRow label={tn.providerLabel}>
          <Select
            value={tunnel.provider} onValueChange={(provider) => void save({ provider: provider as RemoteTunnelConfig["provider"] })} size="md"
            options={[{ value: "cloudflare", label: tn.cloudflare }, { value: "self_hosted_proxy", label: tn.selfHosted }]}
            disabled={busy !== null} aria-label={tn.providerLabel} triggerClassName="w-52 sm:w-80"
          />
        </SettingRow>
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
            <Button variant="ghost" size="sm" disabled={busy !== null} onClick={() => { setHostDraft(null); setPortDraft(null); setFieldError(null); }}>{tr.revert}</Button>
            <Button variant="primary" size="sm" loading={busy === "tunnel"} disabled={busy !== null || !host} onClick={() => void save(edited)}>
              <Save className="h-3.5 w-3.5" />{t.common.save}
            </Button>
          </div>
        )}
        {listening && !dirty && !check.result?.ok && <TunnelSetup tunnel={tunnel} />}
        {listening && !dirty && <RemoteCheckRow result={check.result} disabled={busy !== null} onRecheck={check.again} />}
      </div>
      {dialog}
    </SettingSection>
  );
}

/** What has to be set up outside Zeno. */
function TunnelSetup({ tunnel }: { tunnel: RemoteTunnelConfig }) {
  const tn = useT().settings.remote.tunnel;
  const [kind, setKind] = useState<ProxyKind>("nginx");
  const [open, setOpen] = useState(false);
  const { copied, copy } = useCopyFeedback();
  const target = `http://127.0.0.1:${tunnel.port}`;
  const example = PROXY_EXAMPLES[kind](tunnel);
  return (
    <div className="space-y-2 py-3.5 text-xs leading-relaxed text-stone-600">
      <p>{tunnel.provider === "cloudflare" ? tn.cloudflareSetup(tunnel.host) : tn.proxySetup}</p>
      <CommandLine command={target} />
      {tunnel.provider === "self_hosted_proxy" && (
        <>
          <Button variant="ghost" size="xs" aria-expanded={open} onClick={() => setOpen((v) => !v)}>{open ? tn.hideExample : tn.showExample}</Button>
          <Collapsible open={open}>
            <div className="space-y-2">
              <div className="flex items-center justify-between gap-2">
                <SegmentedControl options={[{ value: "nginx", label: "Nginx" }, { value: "caddy", label: "Caddy" }]} value={kind} onChange={setKind} />
                <Button variant="ghost" size="icon-xs" onClick={() => copy(example)} aria-label={tn.copyExample}><CopyIcon copied={copied} /></Button>
              </div>
              <pre className="overflow-x-auto rounded-lg border border-border-subtle bg-subtle px-3 py-2 font-mono text-xs text-stone-800">{example}</pre>
            </div>
          </Collapsible>
        </>
      )}
    </div>
  );
}
