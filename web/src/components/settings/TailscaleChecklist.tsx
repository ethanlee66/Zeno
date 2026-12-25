import type { ReactNode } from "react";
import { CheckCircle2, Circle, TriangleAlert } from "lucide-react";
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

/** What is still missing before a phone can reach this computer. Zeno only shows the command, it never runs it. */
export function TailscaleChecklist({ tailscale }: { tailscale: RemoteTailscaleResponse }) {
  const tt = useT().settings.remote.tailscale;
  const { copied, copy } = useCopyFeedback();
  const { state, serving, funnel, serve_command: command } = tailscale;
  const running = state === "running";
  return (
    <div className="space-y-2.5 py-3.5 last:pb-0">
      {running && serving ? <Step done>{tt.ready}</Step> : (
        <>
          <Step done={running}>{tt[state]}</Step>
          <Step done={serving}>{serving ? tt.forwarded : tt.forward}</Step>
          {!serving && (
            <div className="ml-5.5 flex items-center gap-2 rounded-lg border border-border-subtle bg-subtle py-1 pr-1 pl-3">
              <code className="min-w-0 flex-1 font-mono text-xs break-all text-stone-800">{command}</code>
              <Tooltip content={copied ? tt.copied : tt.copy}>
                <Button variant="ghost" size="icon-xs" onClick={() => copy(command)} aria-label={tt.copy}><CopyIcon copied={copied} /></Button>
              </Tooltip>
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
