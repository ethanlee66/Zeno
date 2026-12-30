import { useMemo } from "react";
import {
  AlertCircle, Check, Eye, RefreshCw,
} from "lucide-react";
import { buildFileRawUrl } from "../../api";
import { useT } from "../../i18n";
import type { AttachmentNote, DomainId, TaskInputRef } from "../../types";
import { filePreviewBus, targetFromTaskInput, type FilePreviewItem } from "../../utils/filePreviewBus";
import { AttachmentTile } from "../AttachmentTile";
import { Tooltip } from "../ui";

export interface TodoComposerAttachment {
  key: string;
  name: string;
  size: number;
  isImage: boolean;
  status: "uploading" | "ready";
  auto?: boolean;
  previewUrl?: string;
  localFile?: File;
  inputRef?: TaskInputRef;
}

const IMAGE_EXT_RE = /\.(png|jpe?g|gif|webp|bmp|heic|heif|svg)$/i;

export function isImageFileName(name: string, mime?: string): boolean {
  if (mime && mime.startsWith("image/")) return true;
  return IMAGE_EXT_RE.test(name);
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(bytes < 10 * 1024 ? 1 : 0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function attachmentDetail(size: number, badge?: string): string {
  return [formatBytes(size), badge].filter(Boolean).join(" · ");
}

/** Thumbnail source of an image attachment: the local copy, else the stored file. */
export function thumbUrlOf(item: FilePreviewItem): string | undefined {
  if (!(item.isImage ?? isImageFileName(item.name))) return undefined;
  return item.localPreviewUrl ?? (item.target && buildFileRawUrl(item.target, true));
}

function sameWechatFileName(a: string, b: string): boolean {
  const clean = (v: string) => v.trim().toLowerCase();
  const ca = clean(a);
  const cb = clean(b);
  if (ca === cb) return true;
  const dotB = cb.lastIndexOf(".");
  const stemB = dotB > 0 ? cb.slice(0, dotB) : cb;
  const extB = dotB > 0 ? cb.slice(dotB) : "";
  if (extB && !ca.endsWith(extB)) return false;
  const stemA = extB ? ca.slice(0, ca.length - extB.length) : ca;
  if (!stemA.startsWith(stemB)) return false;
  const rest = stemA.slice(stemB.length).trim();
  return /^\(\d{1,4}\)$/.test(rest);
}

export interface TodoAttachmentStripProps {
  domain: DomainId;
  items: TodoComposerAttachment[];
  notes: AttachmentNote[];
  picks: Record<string, string>;
  rechecking: boolean;
  disabled?: boolean;
  onRemove: (key: string) => void;
  onPickCandidate: (noteKey: string, attachmentId: string) => void;
  onRecheckWechat: () => void;
}

export function TodoAttachmentStrip({
  domain,
  items,
  notes,
  picks,
  rechecking,
  disabled = false,
  onRemove,
  onPickCandidate,
  onRecheckWechat,
}: TodoAttachmentStripProps) {
  const tw = useT().todos.workbench;

  const previewItems = useMemo<FilePreviewItem[]>(
    () =>
      items.map((item) => ({
        key: item.key,
        name: item.name,
        size: item.size,
        badge: item.auto ? tw.sourceBadgeAuto : undefined,
        isImage: item.isImage,
        localPreviewUrl: item.previewUrl,
        localFile: item.localFile,
        target: item.inputRef ? targetFromTaskInput(domain, item.inputRef) : undefined,
      })),
    [domain, items, tw.sourceBadgeAuto],
  );

  const wechatMisses = notes.filter(
    (n) =>
      n.status === "unavailable"
      && n.reason === "not_found"
      && n.source_kind === "wechat"
      && !items.some((i) => sameWechatFileName(i.name, n.name)),
  );
  const otherUnavailable = notes.filter(
    (n) =>
      n.status === "unavailable"
      && !(n.reason === "not_found" && n.source_kind === "wechat")
      && !items.some(
        (i) =>
          i.name.trim().toLowerCase() === n.name.trim().toLowerCase()
          && (!i.inputRef?.source_id || i.inputRef.source_id === n.source_id),
      ),
  );
  const pendingPicks = notes.filter((n) => n.status === "pending_pick" && (n.candidates?.length ?? 0) > 0);

  if (items.length === 0 && wechatMisses.length === 0 && otherUnavailable.length === 0 && pendingPicks.length === 0) {
    return null;
  }

  const missingNames = Array.from(new Set(wechatMisses.map((n) => n.name)));
  const canRefetchOther = otherUnavailable.some(
    (n) =>
      (n.source_kind === "mail" && (n.reason === "expired" || n.reason === "not_found" || n.reason === "too_large"))
      || (n.source_kind === "feishu" && n.reason === "not_found"),
  );
  const formatUnavailableItem = (n: AttachmentNote) => {
    const reasons = tw.attachmentReason as Record<string, string>;
    const reasonText = (n.reason ? reasons[n.reason] : undefined) ?? tw.attachmentReason.fallback;
    const sizeText = formatBytes(n.size);
    const label = sizeText ? `${n.name} (${sizeText})` : n.name;
    return `${label} · ${reasonText}`;
  };
  const unavailableSummary = Array.from(new Set(otherUnavailable.map(formatUnavailableItem)));

  return (
    <div className="space-y-1.5 border-b border-stone-200/60 px-3.5 pt-2.5 pb-2">
      {items.length > 0 && (
        // Three rows; the edge of a fourth shows that the list scrolls.
        <div className="flex max-h-60 flex-wrap gap-2 overflow-y-auto">
          {items.map((item, idx) => (
            <AttachmentTile
              key={item.key}
              name={item.name}
              detail={attachmentDetail(item.size, previewItems[idx].badge)}
              imageUrl={thumbUrlOf(previewItems[idx])}
              busy={item.status === "uploading"}
              openLabel={tw.previewAttachment(item.name)}
              onOpen={() => filePreviewBus.open({ items: previewItems, index: idx })}
              removeLabel={tw.removeAttachment(item.name)}
              onRemove={disabled ? undefined : () => onRemove(item.key)}
            />
          ))}
        </div>
      )}

      {pendingPicks.map((note) => {
        const chosen = picks[note.key] ?? "";
        const cands = note.candidates ?? [];
        const candPreviews: FilePreviewItem[] = cands.map((c) => ({
          key: `cand:${note.key}:${c.attachment_id}`,
          name: c.name,
          size: c.size,
          isImage: isImageFileName(c.name),
          target: {
            kind: "source_attachment",
            domain,
            source_id: note.source_id,
            attachment_id: c.attachment_id,
          },
        }));
        return (
          <div key={note.key} className="flex flex-wrap items-center gap-1.5 text-xs text-ink-2">
            <span className="text-ink-3">{tw.ambiguousPickHint(note.name)}</span>
            {cands.map((cand, cIdx) => {
              const active = chosen === cand.attachment_id;
              const sizeLabel = formatBytes(cand.size);
              return (
                <div
                  key={cand.attachment_id}
                  className={`inline-flex items-center rounded-md text-xs transition ${
                    active ? "bg-stone-800 text-stone-50" : "bg-inset text-ink-2 hover:bg-hover-2 hover:text-ink"
                  }`}
                >
                  <button
                    type="button"
                    disabled={disabled}
                    onClick={() => onPickCandidate(note.key, active ? "" : cand.attachment_id)}
                    className="inline-flex cursor-pointer items-center gap-1 rounded-l-md py-0.5 pr-1.5 pl-2 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                  >
                    {active && <Check className="h-3 w-3 shrink-0" aria-hidden="true" />}
                    <span className="max-w-[160px] truncate">{cand.name}</span>
                    {sizeLabel && <span className="font-mono text-2xs tabular-nums opacity-75">{sizeLabel}</span>}
                  </button>
                  <Tooltip content={tw.previewAttachment(cand.name)}>
                    <button
                      type="button"
                      onClick={() => filePreviewBus.open({ items: candPreviews, index: cIdx })}
                      aria-label={tw.previewAttachment(cand.name)}
                      className="mr-0.5 flex size-5 items-center justify-center rounded opacity-75 transition hover:opacity-100 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                    >
                      <Eye className="h-3 w-3" aria-hidden="true" />
                    </button>
                  </Tooltip>
                </div>
              );
            })}
          </div>
        );
      })}

      {wechatMisses.length > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-amber-50/80 px-2.5 py-1.5 text-xs text-amber-900">
          <span className="flex min-w-0 items-center gap-1.5">
            <AlertCircle className="h-3.5 w-3.5 shrink-0 text-amber-700" aria-hidden="true" />
            <span className="truncate">{tw.wechatMissingHint(missingNames)}</span>
          </span>
          <button
            type="button"
            disabled={rechecking || disabled}
            onClick={onRecheckWechat}
            className="inline-flex shrink-0 items-center gap-1 rounded-md bg-amber-100/90 px-2 py-0.5 text-xs font-medium text-amber-900 transition hover:bg-amber-200/80 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none disabled:opacity-60"
          >
            <RefreshCw className={`h-3 w-3 ${rechecking ? "animate-spin" : ""}`} aria-hidden="true" />
            <span>{rechecking ? tw.recheckingWechat : tw.recheckWechat}</span>
          </button>
        </div>
      )}

      {otherUnavailable.length > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-amber-50/80 px-2.5 py-1.5 text-xs text-amber-900">
          <span className="flex min-w-0 items-center gap-1.5">
            <AlertCircle className="h-3.5 w-3.5 shrink-0 text-amber-700" aria-hidden="true" />
            <span className="truncate" title={tw.sourceUnavailableHint(unavailableSummary)}>
              {tw.sourceUnavailableHint(unavailableSummary)}
            </span>
          </span>
          {canRefetchOther && (
            <button
              type="button"
              disabled={rechecking || disabled}
              onClick={onRecheckWechat}
              className="inline-flex shrink-0 items-center gap-1 rounded-md bg-amber-100/90 px-2 py-0.5 text-xs font-medium text-amber-900 transition hover:bg-amber-200/80 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none disabled:opacity-60"
            >
              <RefreshCw className={`h-3 w-3 ${rechecking ? "animate-spin" : ""}`} aria-hidden="true" />
              <span>{rechecking ? tw.refetchingAttachments : tw.refetchAttachments}</span>
            </button>
          )}
        </div>
      )}
    </div>
  );
}
