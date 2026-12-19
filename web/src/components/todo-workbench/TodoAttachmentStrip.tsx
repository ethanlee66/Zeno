import {
  AlertCircle, Check, FileText, Image as ImageIcon, Loader2, RefreshCw, X,
} from "lucide-react";
import { useT } from "../../i18n";
import type { AttachmentNote, TaskInputRef } from "../../types";
import { Tooltip } from "../ui";

export interface TodoComposerAttachment {
  key: string;
  name: string;
  size: number;
  isImage: boolean;
  status: "uploading" | "ready";
  auto?: boolean;
  previewUrl?: string;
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

  const wechatMisses = notes.filter(
    (n) =>
      n.status === "unavailable"
      && n.reason === "not_found"
      && n.source_kind === "wechat"
      && !items.some((i) => sameWechatFileName(i.name, n.name)),
  );
  const pendingPicks = notes.filter((n) => n.status === "pending_pick" && (n.candidates?.length ?? 0) > 0);

  if (items.length === 0 && wechatMisses.length === 0 && pendingPicks.length === 0) {
    return null;
  }

  const missingNames = Array.from(new Set(wechatMisses.map((n) => n.name)));

  return (
    <div className="space-y-1.5 border-b border-stone-200/60 px-3.5 pt-2.5 pb-2">
      {items.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5">
          {items.map((item) => {
            const sizeText = formatBytes(item.size);
            return (
              <div
                key={item.key}
                className="group inline-flex max-w-[260px] items-center gap-1.5 rounded-lg bg-inset px-2 py-1 text-xs text-ink"
              >
                {item.status === "uploading" ? (
                  <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-ink-3" aria-hidden="true" />
                ) : item.previewUrl ? (
                  <img
                    src={item.previewUrl}
                    alt={item.name}
                    className="size-5 shrink-0 rounded object-cover"
                  />
                ) : item.isImage ? (
                  <ImageIcon className="h-3.5 w-3.5 shrink-0 text-ink-3" aria-hidden="true" />
                ) : (
                  <FileText className="h-3.5 w-3.5 shrink-0 text-ink-3" aria-hidden="true" />
                )}
                <span className="truncate font-normal" title={item.name}>
                  {item.name}
                </span>
                {sizeText && (
                  <span className="shrink-0 font-mono text-2xs text-ink-3">{sizeText}</span>
                )}
                {item.auto && (
                  <span className="shrink-0 rounded bg-hover-2 px-1 py-0.5 text-2xs text-ink-3">
                    {tw.sourceBadgeAuto}
                  </span>
                )}
                {!disabled && (
                  <Tooltip content={tw.removeAttachment(item.name)}>
                    <button
                      type="button"
                      onClick={() => onRemove(item.key)}
                      aria-label={tw.removeAttachment(item.name)}
                      className="ml-0.5 flex size-4 shrink-0 items-center justify-center rounded text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25"
                    >
                      <X className="h-3 w-3" aria-hidden="true" />
                    </button>
                  </Tooltip>
                )}
              </div>
            );
          })}
        </div>
      )}

      {pendingPicks.map((note) => {
        const chosen = picks[note.key] ?? "";
        return (
          <div key={note.key} className="flex flex-wrap items-center gap-1.5 text-xs text-ink-2">
            <span className="text-ink-3">{tw.ambiguousPickHint(note.name)}</span>
            {note.candidates?.map((cand) => {
              const active = chosen === cand.attachment_id;
              const sizeLabel = formatBytes(cand.size);
              return (
                <button
                  key={cand.attachment_id}
                  type="button"
                  disabled={disabled}
                  onClick={() => onPickCandidate(note.key, active ? "" : cand.attachment_id)}
                  className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-xs transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 ${
                    active
                      ? "bg-stone-800 text-stone-50"
                      : "bg-inset text-ink-2 hover:bg-hover-2 hover:text-ink"
                  }`}
                >
                  {active && <Check className="h-3 w-3 shrink-0" aria-hidden="true" />}
                  <span className="max-w-[160px] truncate">{cand.name}</span>
                  {sizeLabel && <span className="font-mono text-2xs opacity-75">{sizeLabel}</span>}
                </button>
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
            className="inline-flex shrink-0 items-center gap-1 rounded-md bg-amber-100/90 px-2 py-0.5 text-xs font-medium text-amber-900 transition hover:bg-amber-200/80 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 disabled:opacity-60"
          >
            <RefreshCw className={`h-3 w-3 ${rechecking ? "animate-spin" : ""}`} aria-hidden="true" />
            <span>{rechecking ? tw.recheckingWechat : tw.recheckWechat}</span>
          </button>
        </div>
      )}
    </div>
  );
}
