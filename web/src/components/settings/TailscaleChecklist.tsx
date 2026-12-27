import type { ReactNode } from "react";
import { CheckCircle2, Circle, ExternalLink, RotateCw, TriangleAlert, Zap } from "lucide-react";
import { useT } from "../../i18n";
import type { RemoteTailscaleResponse } from "../../types";
import { useCopyFeedback } from "../../utils/common";
import { Button, CopyIcon, Tooltip } from "../ui";

function Step({ done, children }: { done: boolean; children: ReactNode }) {
  const Icon = done ? CheckCircle2 : Circle;
  return (
    <div className={`flex items-center gap-2 text-xs ${done ? "text-stone-500" : "text-stone-900"}`}>
      <Icon className={`h-3.5 w-3.5 shrink-0 ${done ? "text-emerald-600" : "text-stone-400"}`} aria-hidden="true" />{children}
    </div>
  );
}

export interface TailscaleChecklistProps {
  tailscale: RemoteTailscaleResponse;
  oneClickKind: "setup_all" | "enable_serve" | null;
  configuring: boolean;
  disabled: boolean;
  serveError: string | null;
  serveActionUrl: string | null;
  onOneClick: () => void;
}

/** What is still missing before a phone can reach this computer, with explicit one-click serve setup and manual command fallback. */
export function TailscaleChecklist({
  tailscale, oneClickKind, configuring, disabled, serveError, serveActionUrl, onOneClick,
}: TailscaleChecklistProps) {
  const tt = useT().settings.remote.tailscale;
  const { copied, copy } = useCopyFeedback();
  const { state, serving, funnel, serve_command: command } = tailscale;
  const running = state === "running";
  return (
    <div className="space-y-2.5 py-3.5 last:pb-0">
      {running && serving && !oneClickKind ? <Step done>{tt.ready}</Step> : (
        <>
          <Step done={running}>{tt[state]}</Step>
          <Step done={serving}>{serving ? tt.forwarded : tt.forward}</Step>
          {oneClickKind && (
            <div className="ml-5.5 flex flex-wrap items-center gap-2">
              <Button variant="primary" size="sm" loading={configuring} disabled={disabled} onClick={onOneClick}>
                <Zap className="h-3.5 w-3.5" />
                {configuring ? tt.configuring : oneClickKind === "setup_all" ? tt.oneClickSetup : tt.oneClickServe}
              </Button>
            </div>
          )}
          {(serveError || serveActionUrl) && (
            <div role="alert" className="ml-5.5 space-y-2 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2.5 text-xs leading-relaxed text-amber-900">
              <div className="flex items-start gap-2">
                <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" aria-hidden="true" />
                <span className="min-w-0">{serveError || tt.serveDisabledHint}</span>
              </div>
              <div className="flex flex-wrap items-center gap-2 pl-5.5">
                {serveActionUrl && (
                  <a
                    href={serveActionUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="inline-flex h-7 items-center gap-1.5 rounded-md border border-amber-300 bg-white px-2.5 text-xs font-medium text-amber-900 transition-colors hover:bg-amber-100/60"
                  >
                    <ExternalLink className="h-3 w-3" aria-hidden="true" />
                    {tt.openAdmin}
                  </a>
                )}
                {oneClickKind && (
                  <Button variant="secondary" size="xs" loading={configuring} disabled={disabled} onClick={onOneClick}>
                    <RotateCw className="h-3 w-3" />{tt.retryServe}
                  </Button>
                )}
              </div>
            </div>
          )}
          {!serving && (
            <div className="ml-5.5 space-y-1">
              <p className="text-2xs text-stone-500">{tt.manualCommand}</p>
              <div className="flex items-center gap-2 rounded-lg border border-border-subtle bg-subtle py-1 pr-1 pl-3">
                <code className="min-w-0 flex-1 font-mono text-xs break-all text-stone-800">{command}</code>
                <Tooltip content={copied ? tt.copied : tt.copy}>
                  <Button variant="ghost" size="icon-xs" onClick={() => copy(command)} aria-label={tt.copy}><CopyIcon copied={copied} /></Button>
                </Tooltip>
              </div>
            </div>
          )}
        </>
      )}
      {funnel && (
        <div role="alert" className="flex items-start gap-2 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2 text-xs leading-relaxed text-amber-900">
          <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" aria-hidden="true" /><span className="min-w-0">{tt.funnel}</span>
        </div>
      )}
    </div>
  );
}
