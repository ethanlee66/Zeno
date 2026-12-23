// Ask Zeno attachments (images + documents): pure validation, per-message caps and composer helpers.
// Limits mirror the backend (backend/src/chat_attachments.rs): ≤6 per message of which ≤4 images;
// images PNG / JPEG / WebP / GIF ≤5MB (after client downscaling), files ≤20MB.
import { tr } from "../../i18n";
import type { ChatAttachmentKind, ChatAttachmentMeta, ChatUploadedAttachment } from "../../types";

export const CHAT_ATTACHMENT_MAX_COUNT = 6;
export const CHAT_IMAGE_MAX_COUNT = 4;
export const CHAT_IMAGE_MAX_BYTES = 5 * 1024 * 1024;
export const CHAT_FILE_MAX_BYTES = 20 * 1024 * 1024;
export const CHAT_IMAGE_MIMES = ["image/png", "image/jpeg", "image/webp", "image/gif"];
const IMAGE_EXTS = ["png", "jpg", "jpeg", "webp", "gif"];
export const CHAT_FILE_EXTS = [
  "pdf", "docx", "pptx", "xlsx", "csv", "tsv", "txt", "md", "markdown", "json", "yaml", "yml", "toml", "xml", "log", "ini",
  "py", "js", "ts", "tsx", "jsx", "rs", "go", "java", "kt", "swift", "c", "h", "cpp", "hpp", "cs", "rb", "php", "sh", "sql",
  "vue", "html", "css", "scss",
];
const LEGACY_OFFICE: Record<string, string> = { doc: "docx", xls: "xlsx", ppt: "pptx" };
/** `accept` for the hidden file picker: image MIME types plus every document extension. */
export const CHAT_ATTACH_ACCEPT = [...CHAT_IMAGE_MIMES, ...CHAT_FILE_EXTS.map((e) => `.${e}`)].join(",");

export const extOf = (name: string): string => {
  const at = name.lastIndexOf(".");
  return at > 0 && at < name.length - 1 ? name.slice(at + 1).toLowerCase() : "";
};

export const formatBytes = (n: number): string =>
  n < 1024 ? `${n}B` : n < 1024 * 1024 ? `${Math.max(1, Math.round(n / 1024))}KB` : `${(n / 1024 / 1024).toFixed(1)}MB`;

export type FileCheck = { ok: true; kind: ChatAttachmentKind } | { ok: false; error: string };

/** Classifies one picked / pasted / dropped file, or explains (localized) why it can't be attached. */
export function checkAttachmentFile(f: { name: string; type: string; size: number }): FileCheck {
  const t = tr().ask.attach;
  const label = f.name || t.file, ext = extOf(f.name), type = f.type.toLowerCase();
  if (CHAT_IMAGE_MIMES.includes(type) || (!type && IMAGE_EXTS.includes(ext))) {
    if (f.size === 0) return { ok: false, error: t.empty(label) };
    // Static images are downscaled to ≤5MB before upload; GIFs (and type-less images) are sent as-is.
    if ((type === "image/gif" || !type) && f.size > CHAT_IMAGE_MAX_BYTES) return { ok: false, error: t.imageTooBig(label, formatBytes(f.size)) };
    return { ok: true, kind: "image" };
  }
  if (LEGACY_OFFICE[ext]) return { ok: false, error: t.legacyOffice(label, LEGACY_OFFICE[ext]) };
  if (type.startsWith("image/") || IMAGE_EXTS.includes(ext) || ext === "svg") {
    return { ok: false, error: t.imageUnsupported(label) };
  }
  if (!CHAT_FILE_EXTS.includes(ext)) {
    return { ok: false, error: t.unsupported(label) };
  }
  if (f.size === 0) return { ok: false, error: t.empty(label) };
  if (f.size > CHAT_FILE_MAX_BYTES) return { ok: false, error: t.fileTooBig(label, formatBytes(f.size)) };
  return { ok: true, kind: "file" };
}

const countImages = (list: readonly { kind: ChatAttachmentKind }[]) => list.filter((a) => a.kind === "image").length;

/**
 * Admits incoming attachments (in order) on top of `existing` within the per-message caps.
 * Returns the indices of admitted items and a localized notice for anything ignored.
 */
export function admitAttachments(existing: readonly { kind: ChatAttachmentKind }[], incoming: readonly ChatAttachmentKind[]): { accepted: number[]; notice?: string } {
  let total = existing.length, images = countImages(existing), overTotal = 0, overImages = 0;
  const accepted: number[] = [];
  incoming.forEach((kind, i) => {
    if (total >= CHAT_ATTACHMENT_MAX_COUNT) { overTotal++; return; }
    if (kind === "image" && images >= CHAT_IMAGE_MAX_COUNT) { overImages++; return; }
    accepted.push(i); total++;
    if (kind === "image") images++;
  });
  const t = tr().ask.attach;
  const parts = [
    overTotal && t.overTotal(CHAT_ATTACHMENT_MAX_COUNT, overTotal),
    overImages && t.overImages(CHAT_IMAGE_MAX_COUNT, overImages),
  ].filter(Boolean);
  return { accepted, notice: parts.length ? parts.join(t.noticeSep) : undefined };
}

/** Why a set of attachments can't go out as one message (null = within caps). */
export function attachmentCapError(list: readonly { kind: ChatAttachmentKind }[]): string | null {
  const t = tr().ask.attach;
  if (list.length > CHAT_ATTACHMENT_MAX_COUNT) return t.capTotal(CHAT_ATTACHMENT_MAX_COUNT, list.length - CHAT_ATTACHMENT_MAX_COUNT);
  const images = countImages(list);
  if (images > CHAT_IMAGE_MAX_COUNT) return t.capImages(CHAT_IMAGE_MAX_COUNT, images - CHAT_IMAGE_MAX_COUNT);
  return null;
}

/** Joins two message drafts the way the queue does (blank parts dropped, paragraphs separated by an empty line). */
export const joinDraftText = (first: string, second: string): string => [first.trim(), second.trim()].filter(Boolean).join("\n\n");

/** A user-bubble attachment: images open in the lightbox, files download from `url`. */
export interface AskAttachment { id?: string; name: string; url: string; kind: ChatAttachmentKind; size?: number; }

export const attachmentUrl = (sessionId: string, id: string) =>
  `/api/chat/attachments/${encodeURIComponent(sessionId)}/${encodeURIComponent(id)}`;

/** Old records carry no `kind`; they are always images. */
export const toAskAttachments = (sessionId: string, list: ChatAttachmentMeta[] | undefined): AskAttachment[] | undefined =>
  list?.length ? list.map((a) => ({ id: a.id, name: a.name, url: attachmentUrl(sessionId, a.id), kind: a.kind === "file" ? "file" : "image", size: a.size })) : undefined;

/** Attachments of a sent message as ready composer items, to send them again in the same session. */
export const resendAttachments = (list: readonly AskAttachment[] | undefined): ReadyAttachment[] =>
  (list ?? []).flatMap((a) => (a.id ? [{
    key: `resend-${a.id}`, name: a.name, kind: a.kind, size: a.size ?? 0, status: "ready" as const,
    previewUrl: a.kind === "image" ? a.url : undefined, meta: { id: a.id, name: a.name, mime: "", size: a.size ?? 0, kind: a.kind },
  }] : []));

export const imageAttachments = <T extends { kind: ChatAttachmentKind }>(list: readonly T[] | undefined): T[] => (list ?? []).filter((a) => a.kind === "image");

/**
 * A composer attachment: images are `processing` (downscaling) then `uploading`; files go straight to `uploading`.
 * Once `ready` it only holds the server meta (no bytes); image previews switch from a local object URL to the server URL.
 */
export interface ComposerAttachment {
  key: string; name: string; kind: ChatAttachmentKind; size: number;
  status: "processing" | "uploading" | "ready";
  previewUrl?: string; meta?: ChatUploadedAttachment;
  /** Kept in memory only so "Send in new chat" can re-upload into the fresh session. */
  sourceFile?: File;
}
export type ReadyAttachment = ComposerAttachment & { status: "ready"; meta: ChatUploadedAttachment };
export const isReadyAttachment = (a: ComposerAttachment): a is ReadyAttachment => a.status === "ready" && Boolean(a.meta);
