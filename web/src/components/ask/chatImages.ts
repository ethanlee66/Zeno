// Image attachments for Ask Zeno: client-side downscaling before upload (limits live in ./chatAttachments).
import { tr } from "../../i18n";
import { CHAT_IMAGE_MAX_BYTES, CHAT_IMAGE_MIMES as ACCEPTED } from "./chatAttachments";

const MAX_EDGE = 2000;
const QUALITY_STEPS = [0.85, 0.72];
const SCALE_STEPS = [1, 0.75, 0.55];

export class ChatImageError extends Error {}

const fmtMb = (n: number) => `${(n / 1024 / 1024).toFixed(1)}MB`;
const EXT_OF: Record<string, string> = { "image/png": "png", "image/jpeg": "jpg", "image/webp": "webp", "image/gif": "gif" };
const withExt = (name: string, mime: string) => {
  const ext = EXT_OF[mime];
  if (!ext) return name;
  const base = name.replace(/\.[A-Za-z0-9]{1,5}$/, "");
  return `${base || "image"}.${ext}`;
};

async function decode(file: File): Promise<{ source: CanvasImageSource; width: number; height: number; close: () => void }> {
  if (typeof createImageBitmap === "function") {
    try {
      const bmp = await createImageBitmap(file);
      return { source: bmp, width: bmp.width, height: bmp.height, close: () => bmp.close() };
    } catch { /* fall back to <img> decoding */ }
  }
  const url = URL.createObjectURL(file);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    return { source: img, width: img.naturalWidth, height: img.naturalHeight, close: () => URL.revokeObjectURL(url) };
  } catch {
    URL.revokeObjectURL(url);
    throw new ChatImageError(tr().ask.attach.unreadable(file.name || tr().ask.attach.image));
  }
}

const toBlob = (canvas: HTMLCanvasElement, type: string, quality?: number) =>
  new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, type, quality));

/** Encode candidates per source type; PNG keeps lossless first, and only JPEG drops transparency (painted on white). */
const encodeTypes = (mime: string) => (mime === "image/jpeg" ? ["image/jpeg"] : mime === "image/webp" ? ["image/webp", "image/jpeg"] : ["image/png", "image/webp", "image/jpeg"]);

/**
 * Validates and shrinks one image: longest side ≤ 2000px and ≤ 5MB, re-encoding (WebP / JPEG ~0.85) when needed.
 * GIFs are sent as-is (canvas would drop the animation) and rejected above 5MB.
 */
export async function prepareChatImage(file: File): Promise<{ name: string; mime: string; size: number; blob: Blob }> {
  const t = tr().ask.attach;
  const label = file.name || t.image;
  if (!ACCEPTED.includes(file.type)) throw new ChatImageError(t.formatOnly(label));
  if (file.type === "image/gif") {
    if (file.size > CHAT_IMAGE_MAX_BYTES) throw new ChatImageError(t.gifTooBig(label, fmtMb(file.size)));
    return { name: file.name || "image.gif", mime: file.type, size: file.size, blob: file };
  }
  const img = await decode(file);
  try {
    const longest = Math.max(img.width, img.height);
    const fit = longest > MAX_EDGE ? MAX_EDGE / longest : 1;
    if (fit === 1 && file.size <= CHAT_IMAGE_MAX_BYTES) {
      return { name: file.name || withExt("image", file.type), mime: file.type, size: file.size, blob: file };
    }
    const canvas = document.createElement("canvas");
    const ctx2d = canvas.getContext("2d");
    if (!ctx2d) throw new ChatImageError(t.cannotProcess);
    for (const step of SCALE_STEPS) {
      canvas.width = Math.max(1, Math.round(img.width * fit * step));
      canvas.height = Math.max(1, Math.round(img.height * fit * step));
      for (const type of encodeTypes(file.type)) {
        ctx2d.clearRect(0, 0, canvas.width, canvas.height);
        if (type === "image/jpeg") { ctx2d.fillStyle = "#ffffff"; ctx2d.fillRect(0, 0, canvas.width, canvas.height); }
        ctx2d.drawImage(img.source, 0, 0, canvas.width, canvas.height);
        for (const q of type === "image/png" ? [undefined] : QUALITY_STEPS) {
          const blob = await toBlob(canvas, type, q);
          // Some engines silently fall back to PNG for unsupported types; trust the blob's real type.
          if (blob && blob.size <= CHAT_IMAGE_MAX_BYTES && ACCEPTED.includes(blob.type)) {
            return { name: withExt(file.name || "image", blob.type), mime: blob.type, size: blob.size, blob };
          }
        }
      }
    }
    throw new ChatImageError(t.stillTooBig(label));
  } finally {
    img.close();
  }
}
