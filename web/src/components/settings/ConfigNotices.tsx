import { RefreshCw, RotateCw, X } from "lucide-react";
import { useT } from "../../i18n";
import { Button, Skeleton, Tooltip } from "../ui";
import { useConfigDraft } from "./ConfigDraftProvider";
import { CARD } from "./formBits";

/** Loading skeleton / load error for a config panel before the shared draft exists. */
export function ConfigLoadFallback() {
  const { loadState, loadError, load } = useConfigDraft();
  const td = useT().settings.domains;
  if (loadState === "loading") return <div className={`${CARD} space-y-3 p-6`}><Skeleton className="h-5 w-48" /><Skeleton className="h-40 w-full rounded-xl" /><Skeleton className="h-40 w-full rounded-xl" /></div>;
  return (
    <div className={`${CARD} p-8 text-center text-xs text-stone-500`}>
      <div className="text-sm font-medium text-stone-700">{loadState === "missing" ? td.apiMissing : td.loadFailedTitle}</div>
      <div className="mt-1 text-xs text-stone-400">{loadError}</div>
      <Button variant="secondary" size="sm" onClick={() => void load()} className="mt-3"><RefreshCw className="h-3.5 w-3.5" />{td.retry}</Button>
    </div>
  );
}

/** Post-save notices (shared by both config panels; only one is visible at a time). */
export function ConfigNotices() {
  const { cfg, notices, setNotices, restarting, restartFeishu } = useConfigDraft();
  const td = useT().settings.domains;
  if (!cfg || notices.length === 0) return null;
  return (
    <div className="rounded-xl bg-emerald-50 px-3 py-2.5 text-xs text-emerald-800 ring-1 ring-emerald-200" role="status">
      <div className="flex items-start gap-2">
        <ul className="min-w-0 flex-1 list-disc space-y-0.5 pl-4">{notices.map((n, i) => <li key={i}>{n}</li>)}</ul>
        <Tooltip content={td.closeNotice}><Button variant="ghost" size="icon-xs" onClick={() => setNotices([])} aria-label={td.closeNoticeAria}><X className="h-3.5 w-3.5" /></Button></Tooltip>
      </div>
      {notices.some((n) => n.includes("feishu-events")) && <Button variant="secondary" size="sm" className="mt-2" loading={restarting} onClick={() => void restartFeishu()}>{!restarting && <RotateCw className="h-3.5 w-3.5" />}{td.restartFeishu}</Button>}
    </div>
  );
}
