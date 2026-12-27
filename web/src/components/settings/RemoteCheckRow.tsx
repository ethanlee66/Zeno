import { CheckCircle2, RefreshCw, TriangleAlert } from "lucide-react";
import { useT } from "../../i18n";
import type { RemoteCheckResponse } from "../../types";
import { Button, RunningSpinner } from "../ui";

/** Whether the address answers over HTTPS. `result`: null while the check runs. */
export function RemoteCheckRow({ result, disabled, onRecheck }: { result: RemoteCheckResponse | null; disabled: boolean; onRecheck: () => void }) {
  const tc = useT().settings.remote.check;
  if (!result) {
    return (
      <div role="status" className="flex items-center gap-2 py-3.5 text-xs text-stone-600 last:pb-0">
        <RunningSpinner size="sm" label={tc.checking} /><span>{tc.checking}</span>
      </div>
    );
  }
  const recheck = <Button variant={result.ok ? "ghost" : "secondary"} size="xs" disabled={disabled} onClick={onRecheck}><RefreshCw className="h-3 w-3" />{tc.recheck}</Button>;
  if (result.ok) {
    return (
      <div className="flex flex-wrap items-center justify-between gap-2 py-3.5 last:pb-0">
        <div className="flex min-w-0 items-center gap-2 text-xs text-stone-900">
          <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-emerald-600" aria-hidden="true" /><span>{tc.ok}</span>
        </div>
        {recheck}
      </div>
    );
  }
  return (
    <div className="py-3.5 last:pb-0">
      <div role="alert" className="flex items-start gap-2 rounded-lg border border-amber-200/90 bg-amber-50/80 px-3 py-2.5 text-xs leading-relaxed text-amber-900">
        <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" aria-hidden="true" />
        <div className="min-w-0 space-y-2">
          <div className="space-y-0.5">
            <p>{result.error || tc.failed}</p>
            <p className="text-amber-800/80">{tc.blockedHint}</p>
          </div>
          {recheck}
        </div>
      </div>
    </div>
  );
}
