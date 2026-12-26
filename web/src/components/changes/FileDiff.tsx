import { memo, useMemo, useState } from "react";
import { fetchFileDiff, type FileDiffRef } from "../../api";
import { useT } from "../../i18n";
import type { DiffHunk } from "../../types";
import { cn } from "../../utils/cn";
import { errMsg } from "../../utils/common";
import { reuseUnchanged } from "../../utils/polled";
import type { SessionScope } from "../../utils/sessionScope";
import { usePolling } from "../../utils/usePolling";
import { Button, Skeleton } from "../ui";
import { diffRows } from "./codeChanges";

const NUM_CLS = "w-10 min-w-10 select-none pr-2 text-right align-top text-ink-3 tabular-nums";

/** The diff of one open file. It is read again when its content or the compared commits change; the old one stays on screen meanwhile. */
export function FileDiff({ scope, stamp, ...file }: FileDiffRef & { scope: SessionScope; stamp: string }) {
  const t = useT().changes;
  const [hunks, setHunks] = useState<DiffHunk[] | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);

  usePolling(async (signal) => {
    try {
      const res = await fetchFileDiff(scope, file, signal);
      if (signal.aborted) return;
      setHunks((prev) => reuseUnchanged(prev, res.hunks));
      setFailed(null);
    } catch (err) {
      if (!signal.aborted) setFailed(errMsg(err, ""));
    }
  }, "once", [attempt, file.base, file.end, file.oldPath, stamp].join("|"));

  if (failed !== null) {
    return (
      <div role="alert" className="flex flex-wrap items-center gap-x-3 gap-y-1.5 px-3 py-2.5 text-xs text-ink-2">
        <span className="min-w-0 [overflow-wrap:anywhere]">{t.diffFailed(failed)}</span>
        <Button variant="secondary" size="xs" onClick={() => { setFailed(null); setHunks(null); setAttempt((n) => n + 1); }}>{t.retry}</Button>
      </div>
    );
  }
  if (!hunks) {
    return (
      <div role="status" aria-label={t.loading} className="space-y-2 px-3 py-3">
        <Skeleton className="h-3 w-2/3" /><Skeleton className="h-3 w-1/2" /><Skeleton className="h-3 w-3/5" />
      </div>
    );
  }
  if (hunks.length === 0) return <p className="px-3 py-2.5 text-xs text-ink-3">{t.noLines}</p>;
  return <DiffTable hunks={hunks} label={file.path} />;
}

const DiffTable = memo(function DiffTable({ hunks, label }: { hunks: DiffHunk[]; label: string }) {
  const t = useT().changes;
  const rows = useMemo(() => diffRows(hunks), [hunks]);
  return (
    <div tabIndex={0} role="group" aria-label={label} className="overflow-x-auto focus-visible:shadow-[inset_0_0_0_2px_var(--focus-outline)] focus-visible:outline-none">
      <table className="w-max min-w-full border-collapse font-mono text-xs leading-5 text-ink">
        <tbody>
          {rows.map((row, i) => (row.kind === "gap" ? (
            <tr key={i} className="bg-inset text-ink-3">
              <td className={NUM_CLS} /><td className={NUM_CLS} />
              <td className="whitespace-pre pr-4 pl-1.5">{[row.hidden > 0 ? t.unchanged(row.hidden) : "", row.heading].filter(Boolean).join(" · ") || "…"}</td>
            </tr>
          ) : (
            <tr key={i} className={cn(row.sign === "+" && "bg-live-ink/10", row.sign === "-" && "bg-danger-ink/10")}>
              <td className={NUM_CLS}>{row.old}</td>
              <td className={NUM_CLS}>{row.new}</td>
              <td className="whitespace-pre pr-4 pl-1.5 [tab-size:4]">
                <span className={cn("inline-block w-3.5 select-none text-ink-3", row.sign === "+" && "text-live-ink", row.sign === "-" && "text-danger-ink")}>{row.sign === "-" ? "−" : row.sign}</span>
                {row.text}
              </td>
            </tr>
          )))}
        </tbody>
      </table>
    </div>
  );
});
