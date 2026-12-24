import { useState } from "react";
import {
  File as FileIcon, FileArchive, FileCode, FileImage, FileJson, FileSpreadsheet, FileText,
  LoaderCircle, Presentation, X, type LucideIcon,
} from "lucide-react";
import { cn } from "../utils/cn";
import { extOf } from "./ask/chatAttachments";
import { Tooltip } from "./ui";

const NEUTRAL = "bg-surface text-ink-2 border-line";
const FILE_LOOKS: { exts: string[]; Icon: LucideIcon; tone: string }[] = [
  { exts: ["pdf"], Icon: FileText, tone: "bg-rose-50 text-rose-600 border-rose-100" },
  { exts: ["xlsx", "xls", "csv", "tsv", "numbers"], Icon: FileSpreadsheet, tone: "bg-emerald-50 text-emerald-600 border-emerald-100" },
  { exts: ["pptx", "ppt", "key"], Icon: Presentation, tone: "bg-amber-50 text-amber-600 border-amber-100" },
  { exts: ["docx", "doc", "pages"], Icon: FileText, tone: "bg-blue-50 text-blue-600 border-blue-100" },
  { exts: ["txt", "md", "markdown", "log"], Icon: FileText, tone: NEUTRAL },
  { exts: ["json", "yaml", "yml", "toml", "xml", "ini"], Icon: FileJson, tone: NEUTRAL },
  { exts: ["zip", "rar", "7z", "tar", "gz", "tgz"], Icon: FileArchive, tone: NEUTRAL },
  { exts: ["png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "heif", "svg"], Icon: FileImage, tone: NEUTRAL },
];

function fileLookOf(ext: string): { Icon: LucideIcon; tone: string } {
  return FILE_LOOKS.find((l) => l.exts.includes(ext)) ?? { Icon: ext ? FileCode : FileIcon, tone: NEUTRAL };
}

/** Remove button in a tile's corner: dark on a picture, quiet on a file card. */
export function removeBtnClass(onImage: boolean): string {
  return cn(
    "absolute top-1 right-1 flex size-5 items-center justify-center rounded-full transition focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
    onImage ? "bg-stone-900/65 text-white hover:bg-stone-900/85" : "text-ink-3 hover:bg-surface hover:text-ink",
  );
}

/** Icon in the colour of its file type, name (a long one is cut before its extension) and a size / hint line. */
export function FileTile({ name, detail, hint, busy = false, className }: {
  name: string; detail: string; hint?: string; busy?: boolean; className?: string;
}) {
  const ext = extOf(name);
  const { Icon, tone } = fileLookOf(ext);
  const stem = ext ? name.slice(0, -(ext.length + 1)) : name;
  return (
    <span className={cn("flex min-w-0 items-center gap-2.5", className)}>
      <span className={cn("flex size-9 shrink-0 items-center justify-center rounded-lg border", busy ? NEUTRAL : tone)}>
        {busy ? <LoaderCircle className="h-4 w-4 animate-spin text-ink-3" aria-hidden="true" /> : <Icon className="h-4 w-4" aria-hidden="true" />}
      </span>
      <span className="min-w-0 flex-1 text-left leading-tight">
        <span className="flex text-xs font-medium text-ink">
          <span className="truncate">{stem}</span>
          {ext && <span className="shrink-0">{name.slice(stem.length)}</span>}
        </span>
        <span className="mt-0.5 block truncate text-xs text-ink-3">
          {detail}{hint && <span className="text-amber-700/80"> · {hint}</span>}
        </span>
      </span>
    </span>
  );
}

/** One attachment of a to-do session: a thumbnail when the browser can show `imageUrl`, else a file card. */
export function AttachmentTile({ name, detail, imageUrl, busy = false, openLabel, onOpen, removeLabel, onRemove }: {
  name: string;
  /** Size and origin; on a thumbnail it is part of the tooltip. */
  detail: string;
  imageUrl?: string;
  busy?: boolean;
  openLabel: string;
  /** Missing when there is nothing to preview. */
  onOpen?: () => void;
  removeLabel?: string;
  onRemove?: () => void;
}) {
  const [failedUrl, setFailedUrl] = useState<string>();
  const isThumb = Boolean(imageUrl) && failedUrl !== imageUrl;
  const body = isThumb ? (
    <img src={imageUrl} alt="" onError={() => setFailedUrl(imageUrl)} className={cn("size-full object-cover", busy && "opacity-60")} />
  ) : (
    <FileTile name={name} detail={detail} busy={busy} className={cn("h-full pl-2.5", onRemove ? "pr-7" : "pr-3")} />
  );
  return (
    <div className={cn("relative h-16 shrink-0 overflow-hidden rounded-xl border border-line bg-inset", isThumb ? "w-16" : "w-[208px] max-w-full")}>
      <Tooltip content={[name, detail].filter(Boolean).join(" · ")}>
        {onOpen ? (
          <button
            type="button"
            onClick={onOpen}
            aria-label={openLabel}
            className={cn(
              "block size-full cursor-pointer rounded-xl transition focus-visible:shadow-[inset_0_0_0_2px_var(--color-brand)] focus-visible:outline-none",
              isThumb ? "hover:opacity-90" : "hover:bg-hover-2",
            )}
          >
            {body}
          </button>
        ) : (
          <div className="size-full">{body}</div>
        )}
      </Tooltip>
      {busy && isThumb && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center">
          <LoaderCircle className="h-4 w-4 animate-spin text-ink-2" aria-hidden="true" />
        </div>
      )}
      {onRemove && (
        <Tooltip content={removeLabel}>
          <button type="button" onClick={onRemove} aria-label={removeLabel} className={removeBtnClass(isThumb)}>
            <X className="h-3 w-3" aria-hidden="true" />
          </button>
        </Tooltip>
      )}
    </div>
  );
}
