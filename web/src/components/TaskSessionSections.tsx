import { useEffect, useMemo, useState } from "react";
import { AlertCircle, BookMarked, Download, ExternalLink, FileText, FolderOpen, Package } from "lucide-react";
import { deliverableUrl, fetchTodoArtifact } from "../api";
import { useT } from "../i18n";
import type { ActionProposal } from "../types";
import { errMsg } from "../utils/common";
import { openLocalFile } from "../utils/localFile";
import { filePreviewBus, previewItemsFromDeliverables } from "../utils/filePreviewBus";
import { isMacPlatform } from "../utils/shortcuts";
import { formatWhen } from "../utils/todoMeta";
import type { ToastFn } from "../utils/useTodoActions";
import { formatBytes } from "./ask/chatAttachments";
import { MarkdownBody } from "./MarkdownBody";
import { SaveToObsidianDialog } from "./notes/SaveToObsidianDialog";
import { Badge, Button, Skeleton, Tooltip } from "./ui";

/** Strips the backend's own file manifest from the `task_delivery` artifact; the list below renders it with downloads. */
function deliveryNotes(md: string): string {
  const cut = Math.max(md.lastIndexOf("\n### 交付物清单\n"), md.lastIndexOf("\n### Deliverables\n")); // i18n-ignore: backend artifact headings
  return (cut >= 0 ? md.slice(0, cut) : md).trim();
}

/** To-do chats are told not to write DELIVERY.md, so only other sessions can miss it. */
const isMissingDeliveryNotes = (p: ActionProposal) =>
  !p.receipt?.delivery?.delivery_md && !(p.created_by === "todo_ade" && !p.payload.acceptance?.length);

/** False when {@link TaskDeliveryPanel} would have nothing to show. */
export const hasDeliveryContent = (p: ActionProposal): boolean => {
  const d = p.receipt?.delivery;
  return Boolean(d && (d.files.length > 0 || d.delivery_md || isMissingDeliveryNotes(p)));
};

/** Folder of the files the session is still working on, when it is Zeno's own (never a repository) and still there. */
function liveDeliverablesDir(p: ActionProposal): string | null {
  const dir = p.receipt?.session_dir?.replace(/[/\\]+$/, "");
  if (!dir || p.receipt?.workspace_reclaimed_at || !dir.replace(/\\/g, "/").includes("/session-workspaces/")) return null;
  return `${dir}/deliverables`;
}

/** Windows folders are recorded with backslashes, file names always with `/`. */
const livePath = (dir: string, name: string) => (dir.includes("\\") ? `${dir}/${name}`.replace(/\//g, "\\") : `${dir}/${name}`);

/** Desktop app: opens the live file or shows it in its folder; the archived copy is downloaded when that fails. */
function LiveFileActions({ path, name, archivedUrl, onToast }: { path: string; name: string; archivedUrl: string | null; onToast?: ToastFn }) {
  const td = useT().verify.card.delivery;
  const tx = useT().misc.richText;
  const [busy, setBusy] = useState(false);
  const revealLabel = isMacPlatform(window.zenoDesktop?.platform) ? tx.revealMac : tx.revealOther;

  async function open(reveal: boolean) {
    if (busy) return;
    setBusy(true);
    try {
      const res = await openLocalFile(path, reveal);
      if (res.ok) return;
      if (!archivedUrl) { onToast?.(res.error || tx.openFailed, { tone: "error" }); return; }
      const link = document.createElement("a");
      link.href = archivedUrl;
      link.download = "";
      link.click();
      onToast?.(td.openedArchived);
    } finally { setBusy(false); }
  }

  return (
    <span className="flex shrink-0 items-center">
      <Tooltip content={td.open}>
        <Button variant="ghost" size="icon-xs" disabled={busy} aria-label={tx.openFile(name)} onClick={() => void open(false)}>
          <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
        </Button>
      </Tooltip>
      <Tooltip content={revealLabel}>
        <Button variant="ghost" size="icon-xs" disabled={busy} aria-label={`${revealLabel} ${name}`} onClick={() => void open(true)}>
          <FolderOpen className="h-3.5 w-3.5" aria-hidden="true" />
        </Button>
      </Tooltip>
    </span>
  );
}

/** Harvested deliverables of a session-folder card: DELIVERY.md (via the todo's `task_delivery` artifact) + archived files.
 *  `bare`: no frame of its own, for a container that already has one. */
export function TaskDeliveryPanel({ proposal, bare = false, onToast }: { proposal: ActionProposal; bare?: boolean; onToast?: ToastFn }) {
  const tc = useT().verify.card;
  const tn = useT().notes.saveDialog;
  const tw = useT().todos.workbench;
  const td = tc.delivery;
  const delivery = proposal.receipt?.delivery ?? null;
  const deliverablePreviews = useMemo(
    () => (delivery ? previewItemsFromDeliverables(proposal.domain, proposal.id, delivery.files) : []),
    [delivery, proposal.domain, proposal.id],
  );
  const todoId = proposal.todo_id ?? null;
  const archivedAt = delivery?.archived_at ?? "";
  const [notes, setNotes] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const [exportOpen, setExportOpen] = useState(false);
  const hasMdFiles = Boolean(delivery?.files.some((f) => f.stored && f.name.toLowerCase().endsWith(".md")));

  useEffect(() => {
    setNotes(null); setLoadErr(null);
    if (!todoId || !archivedAt || !delivery?.delivery_md) return;
    let cancelled = false;
    setLoading(true);
    fetchTodoArtifact(proposal.domain, todoId)
      .then((res) => {
        if (cancelled) return;
        const run = [...(res.artifact?.runs ?? [])].reverse().find((r) => r.kind === "task_delivery");
        setNotes(run ? deliveryNotes(run.markdown) : null);
      })
      .catch((err) => { if (!cancelled) setLoadErr(errMsg(err, td.loadFailed)); })
      .finally(() => { if (!cancelled) setLoading(false); });
    return () => { cancelled = true; };
  }, [proposal.domain, todoId, archivedAt, delivery?.delivery_md, td.loadFailed]);

  if (!delivery || !hasDeliveryContent(proposal)) return null;
  const liveDir = window.zenoDesktop?.openLocalFile ? liveDeliverablesDir(proposal) : null;
  return (
    <div className={bare ? "space-y-2" : "space-y-2.5 rounded-lg border border-stone-200/80 bg-white px-3 py-2.5"}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-stone-600">
          <Package className="h-3.5 w-3.5 text-stone-400" />{td.title}
          {delivery.files.length > 0 && <span className="font-normal tabular-nums text-stone-400">{delivery.files.length}</span>}
        </span>
        <div className="flex items-center gap-2">
          {archivedAt && (
            <span className="text-xs text-stone-400">
              {(delivery.round ?? 0) > 0 && <>{td.round((delivery.round ?? 0) + 1)} · </>}{td.archivedAt(formatWhen(archivedAt, true))}
            </span>
          )}
          {delivery.delivery_md && (
            <Button variant="ghost" size="xs" onClick={() => setExportOpen(true)}>
              <BookMarked className="h-3 w-3" aria-hidden="true" />
              {tn.triggerDelivery}
            </Button>
          )}
        </div>
      </div>

      {isMissingDeliveryNotes(proposal) && (
        <div className="flex items-start gap-1.5 rounded-md border border-amber-200/90 bg-amber-50/80 px-2.5 py-1.5 text-xs leading-relaxed text-amber-900">
          <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" /><span>{td.missing}</span>
        </div>
      )}
      {loading && <div className="space-y-1.5"><Skeleton className="h-3 w-3/4" /><Skeleton className="h-3 w-1/2" /></div>}
      {loadErr && <p className="text-xs text-rose-600">{loadErr}</p>}
      {notes && <div className="max-h-96 overflow-y-auto border-l-2 border-stone-100 pl-3"><MarkdownBody markdown={notes} compact /></div>}

      {delivery.files.length > 0 && (
        <ul className="space-y-0.5">
          {delivery.files.map((f) => {
            const pvIdx = f.stored ? deliverablePreviews.findIndex((p) => p.key === `deliverable:${proposal.domain}:${proposal.id}:${f.index}`) : -1;
            return (
              <li key={f.index} className="flex items-center gap-2 rounded-md px-1.5 py-1 hover:bg-stone-50">
                <span className="w-4 shrink-0 text-right font-mono text-xs tabular-nums text-stone-400">{f.index}</span>
                <FileText className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                {pvIdx >= 0 ? (
                  <button
                    type="button"
                    onClick={() => filePreviewBus.open({ items: deliverablePreviews, index: pvIdx })}
                    aria-label={tw.previewAttachment(f.name)}
                    title={f.name}
                    className="min-w-0 flex-1 cursor-pointer truncate rounded text-left text-xs text-stone-700 underline-offset-2 transition hover:text-stone-900 hover:underline focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                  >
                    {f.name}
                  </button>
                ) : (
                  <span className="min-w-0 flex-1 truncate text-xs text-stone-700" title={f.name}>{f.name}</span>
                )}
                <span className="shrink-0 text-xs tabular-nums text-stone-400">{formatBytes(f.size)}</span>
                {f.suspected_secret && <Badge tone="danger" className="text-2xs">{td.secret}</Badge>}
                {!f.stored && <Badge tone="warn" className="text-2xs">{td.notStored}</Badge>}
                {liveDir ? (
                  <LiveFileActions
                    path={livePath(liveDir, f.name)}
                    name={f.name}
                    archivedUrl={f.stored ? deliverableUrl(proposal.domain, proposal.id, f.index) : null}
                    onToast={onToast}
                  />
                ) : f.stored && (
                  <a href={deliverableUrl(proposal.domain, proposal.id, f.index)} download className="inline-flex h-6 shrink-0 items-center gap-1 rounded-md px-2 text-xs font-medium text-stone-600 transition hover:bg-stone-100 hover:text-stone-900">
                    <Download className="h-3 w-3" aria-hidden="true" />{td.download}
                  </a>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {delivery.ignored > 0 && <p className="text-xs text-stone-400">{td.ignored(delivery.ignored)}</p>}

      {delivery.reply_draft_id && <p className="border-t border-stone-100 pt-2 text-xs leading-relaxed text-emerald-700">{td.replyDraft}</p>}
      {delivery.reply_draft_error && <p className="border-t border-stone-100 pt-2 text-xs leading-relaxed text-amber-700">{td.replyError(delivery.reply_draft_error)}</p>}
      <SaveToObsidianDialog
        open={exportOpen}
        source={exportOpen ? {
          domain: proposal.domain,
          title: proposal.payload.title,
          sourceKind: "task_session",
          todoId: proposal.todo_id ?? undefined,
          sourceIds: proposal.source_ids,
          proposalId: proposal.id,
          hasDeliverableFiles: hasMdFiles,
        } : null}
        onClose={() => setExportOpen(false)}
        onToast={onToast}
      />
    </div>
  );
}
