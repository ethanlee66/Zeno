import { useEffect, useState } from "react";
import { ChevronRight, CircleCheck } from "lucide-react";
import { toast } from "sonner";
import { previewReclaim, runReclaim, type ReclaimItem, type ReclaimPreviewItem, type ReclaimResult, type ReclaimStep } from "../api";
import { useT } from "../i18n";
import type { DomainScope } from "../types";
import { errMsg } from "../utils/common";
import { cn } from "../utils/cn";
import { Badge, Button, Checkbox, Collapsible, Dialog, DialogContent, DialogDescription, DialogTitle, Skeleton } from "./ui";
import { DomainChip, baseName, formatSize, shortPath } from "./worktreeParts";

type Messages = ReturnType<typeof useT>["worktrees"]["reclaim"];

export const reasonText = (t: Messages, code: string) => t.blocker[code] ?? code;

/** Card title, branch or folder name of a reclaim item (preview row, result or log entry). */
export function itemLabel(it: { kind: string; title?: string; branch?: string; path?: string; repo_path?: string }): string {
  if (it.kind === "prune") return baseName(it.repo_path ?? it.path ?? "");
  return it.title || it.branch || baseName(it.path ?? "");
}

function stepText(t: Messages, s: ReclaimStep): string {
  switch (s.op) {
    case "archive_ref": return t.step.archive_ref(s.ref ?? "");
    case "worktree_remove": return t.step.worktree_remove;
    case "branch_delete": return t.step.branch_delete(s.branch ?? "");
    case "branch_keep": return t.step.branch_keep(s.branch ?? "");
    case "remove_dir": return t.step.remove_dir;
    case "keep_deliverables": return t.step.keep_deliverables;
    case "worktree_prune": return t.step.worktree_prune(s.count ?? 0);
    default: return s.op;
  }
}

function PreviewRow({ row, confirmed, onConfirm }: { row: ReclaimPreviewItem; confirmed: boolean; onConfirm: (v: boolean) => void }) {
  const t = useT().worktrees.reclaim;
  const [showIgnored, setShowIgnored] = useState(false);
  const ignored = row.ignored && row.ignored.count > 0 ? row.ignored : null;
  return (
    <li className="px-4 py-3">
      <div className="flex min-w-0 items-center gap-1.5">
        {row.domain && <DomainChip domain={row.domain} />}
        <span className={cn("truncate text-sm", row.ok ? "text-stone-900" : "text-stone-500")} title={itemLabel(row)}>{itemLabel(row)}</span>
        {!row.ok && row.skipped_reason && <Badge className="text-stone-500">{t.dialog.skipped} · {reasonText(t, row.skipped_reason)}</Badge>}
        {row.ok && row.bytes !== null && row.kind !== "prune" && (
          <span className="ml-auto shrink-0 text-xs tabular-nums text-stone-600">{t.dialog.bytes} {formatSize(row.bytes)}</span>
        )}
      </div>
      {row.path && <div className="mt-0.5 truncate font-mono text-xs text-stone-400" title={row.path}>{shortPath(row.path)}</div>}
      {row.detail && <p className="mt-1 text-xs text-stone-500">{row.detail}</p>}
      {row.ok && row.steps.length > 0 && (
        <ol className="mt-1.5 list-decimal space-y-0.5 pl-5 text-xs text-stone-600">
          {row.steps.map((s, i) => <li key={i} className="break-all">{stepText(t, s)}</li>)}
        </ol>
      )}
      {row.ok && ignored && (
        <div className="mt-1.5">
          <Button variant="ghost" size="xs" className="-ml-2 text-amber-700" aria-expanded={showIgnored} onClick={() => setShowIgnored((v) => !v)}>
            <ChevronRight className={cn("h-3.5 w-3.5 transition-transform", showIgnored && "rotate-90")} />
            {t.dialog.ignored(ignored.count, formatSize(ignored.total_bytes))}
          </Button>
          <Collapsible open={showIgnored} mountOnFirstOpen className="grid-cols-1">
            <ul className="mt-1 max-h-40 space-y-0.5 overflow-y-auto rounded-lg bg-stone-50 px-2.5 py-1.5 font-mono text-xs text-stone-600">
              {ignored.entries.map((e) => (
                <li key={e.path} className="flex min-w-0 gap-2">
                  <span className="min-w-0 flex-1 truncate" title={e.path}>{e.path}</span>
                  <span className="shrink-0 tabular-nums text-stone-400">{formatSize(e.bytes)}</span>
                </li>
              ))}
              {ignored.truncated && <li className="font-sans text-stone-400">{t.dialog.ignoredMore}</li>}
            </ul>
          </Collapsible>
        </div>
      )}
      {row.ok && row.needs_confirm && (
        <div className="mt-2 flex items-center gap-2 rounded-lg bg-amber-50 px-2.5 py-1.5 text-xs text-amber-800">
          <Checkbox checked={confirmed} onCheckedChange={onConfirm} aria-label={t.dialog.confirmGuess} />
          <span>{t.dialog.confirmGuess}</span>
        </div>
      )}
    </li>
  );
}

function ResultRow({ r }: { r: ReclaimResult }) {
  const t = useT().worktrees.reclaim;
  return (
    <li className="px-4 py-2.5">
      <div className="flex min-w-0 items-center gap-1.5">
        {r.ok && <CircleCheck className="h-3.5 w-3.5 shrink-0 text-emerald-600" />}
        {r.domain && <DomainChip domain={r.domain} />}
        <span className={cn("truncate text-sm", r.ok ? "text-stone-900" : "text-stone-500")} title={itemLabel(r)}>{itemLabel(r)}</span>
        {!r.ok && r.skipped_reason && <Badge className="text-stone-500">{t.dialog.skipped} · {reasonText(t, r.skipped_reason)}</Badge>}
        <span className="ml-auto shrink-0 text-xs tabular-nums text-stone-600">
          {r.ok && (r.kind === "prune" ? t.dialog.pruned(r.pruned ?? 0) : t.dialog.freed(formatSize(r.freed_bytes)))}
        </span>
      </div>
      {r.detail && <p className="mt-1 text-xs text-stone-500">{r.detail}</p>}
    </li>
  );
}

/** Preview → confirm → results for a batch of reclaim items (second-level dialog over Settings). */
export function ReclaimDialog({ items, domainScope, onClose, onDone }: {
  items: ReclaimItem[] | null; domainScope: DomainScope; onClose: () => void; onDone: () => void;
}) {
  const tw = useT().worktrees.reclaim;
  const t = tw.dialog;
  const [rows, setRows] = useState<ReclaimPreviewItem[] | null>(null);
  const [confirmed, setConfirmed] = useState<Record<number, boolean>>({});
  const [results, setResults] = useState<ReclaimResult[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [running, setRunning] = useState(false);
  const open = items !== null;

  useEffect(() => {
    if (!items) return;
    let alive = true;
    setRows(null); setResults(null); setConfirmed({}); setError(null);
    previewReclaim(items, domainScope)
      .then((res) => { if (alive) setRows(res.items); })
      .catch((err) => { if (alive) setError(errMsg(err, t.previewFailed)); });
    return () => { alive = false; };
  }, [items, domainScope, t.previewFailed]);

  const runnable = (rows ?? []).map((r, i) => r.ok && (!r.needs_confirm || !!confirmed[i]));
  const count = runnable.filter(Boolean).length;

  const run = async () => {
    if (!items || !rows) return;
    const batch = items.flatMap((it, i) => {
      if (!runnable[i]) return [];
      return [it.kind === "worktree" && rows[i].needs_confirm ? { ...it, confirm_guess: true } : it];
    });
    setRunning(true);
    try {
      const res = await runReclaim(batch, domainScope);
      setResults(res.results);
      const ok = res.results.filter((r) => r.ok).length;
      toast.success(tw.toastDone(ok, res.results.length - ok, formatSize(res.freed_bytes)));
      onDone();
    } catch (err) {
      setError(errMsg(err, t.failed));
    } finally {
      setRunning(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={(v) => { if (!v && !running) onClose(); }}>
      <DialogContent className="z-[60] flex max-h-[min(84vh,720px)] max-w-2xl flex-col" overlayClassName="z-[60]" aria-label={t.title}>
        <div className="border-b border-stone-100 px-5 pt-4 pb-3">
          <DialogTitle className="text-base font-semibold text-stone-900">{results ? t.resultsTitle : t.title}</DialogTitle>
          {!results && <DialogDescription className="mt-1 text-xs text-stone-500">{t.desc}</DialogDescription>}
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto">
          {error && <p className="px-5 py-3 text-xs text-rose-600">{error}</p>}
          {!error && !rows && (
            <div className="space-y-2 px-5 py-4" aria-label={t.loading}>
              <Skeleton className="h-14 w-full" />
              <Skeleton className="h-14 w-full" />
            </div>
          )}
          {results ? (
            <ul className="divide-y divide-stone-100">{results.map((r, i) => <ResultRow key={i} r={r} />)}</ul>
          ) : rows && (
            <ul className="divide-y divide-stone-100">
              {rows.map((r, i) => (
                <PreviewRow key={i} row={r} confirmed={!!confirmed[i]} onConfirm={(v) => setConfirmed((c) => ({ ...c, [i]: v }))} />
              ))}
            </ul>
          )}
        </div>
        <div className="flex justify-end gap-2 border-t border-stone-100 px-5 py-3">
          {results ? (
            <Button variant="primary" size="md" onClick={onClose}>{t.close}</Button>
          ) : (
            <>
              <Button variant="secondary" size="md" disabled={running} onClick={onClose}>{t.cancel}</Button>
              <Button variant="danger" size="md" loading={running} disabled={!rows || count === 0} onClick={() => void run()}>{t.run(count)}</Button>
            </>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}

export default ReclaimDialog;
