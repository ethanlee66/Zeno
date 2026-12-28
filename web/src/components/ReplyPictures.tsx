import { useMemo, useState } from "react";
import { Image as ImageIcon } from "lucide-react";
import { useT } from "../i18n";
import type { ReplyImage } from "../types";
import { cn } from "../utils/cn";
import { filePreviewBus, type FilePreviewItem } from "../utils/filePreviewBus";
import { extractFileDisplayName } from "../utils/localFile";
import type { LinePicture } from "../utils/replyImages";
import { LocalFileChip } from "../utils/richText";
import { attachmentUrl } from "./ask/chatAttachments";
import { ExpiredImage } from "./ExpiredImage";

/** The stored pictures of one reply; `pending`: it is still being written, so they are not known yet. */
export interface ReplyImages { session: string; list: ReplyImage[]; pending: boolean; }

const NO_IMAGES: ReplyImage[] = [];

/** Stable between renders; undefined when the reply has no pictures to show. */
export function useReplyImages(session: string | undefined, list: ReplyImage[] = NO_IMAGES, pending = false): ReplyImages | undefined {
  return useMemo(() => (session && (pending || list.length) ? { session, list, pending } : undefined), [session, list, pending]);
}

const entryOf = (images: ReplyImages, src: string): ReplyImage | undefined =>
  images.list.find((e) => e.src === src && e.id) ?? images.list.find((e) => e.src === src);

/** False for a picture the reply knows nothing about: its line stays as written. */
export const isShownPicture = (images: ReplyImages, picture: LinePicture): boolean => images.pending || entryOf(images, picture.src) !== undefined;

const BOX = "aspect-[16/10] w-full rounded-xl border border-border-subtle bg-pill";

function Picture({ url, name, single, onOpen, onFail }: { url: string; name: string; single: boolean; onOpen: () => void; onFail: () => void }) {
  const t = useT().ask.image;
  const [loadedUrl, setLoadedUrl] = useState<string | null>(null);
  // A picture on its own takes its natural shape once that is known; until then it holds the place of the box.
  const natural = single && loadedUrl === url;
  return (
    <button
      type="button"
      aria-label={t.view(name)}
      onClick={(e) => { e.stopPropagation(); onOpen(); }}
      className={cn(
        "block cursor-zoom-in overflow-hidden transition hover:opacity-90 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
        natural ? "w-fit max-w-full rounded-xl border border-border-subtle bg-pill" : BOX,
      )}
    >
      <img
        src={url} alt={name} loading="lazy" onLoad={() => setLoadedUrl(url)} onError={onFail}
        className={natural ? "block max-h-[420px] max-w-full object-contain" : cn("block size-full", single ? "object-contain" : "object-cover object-top")}
      />
    </button>
  );
}

/** The pictures of one line, or of lines that hold nothing else; a click opens them all in the file preview. */
export function ReplyPictures({ pictures, images }: { pictures: LinePicture[]; images: ReplyImages }) {
  const [failed, setFailed] = useState<readonly string[]>([]);
  const { session } = images;
  const single = pictures.length === 1;
  const cells = pictures.map(({ alt, src }) => {
    const entry = entryOf(images, src);
    return { alt, src, name: extractFileDisplayName(src, alt), known: entry !== undefined, id: entry?.id && !failed.includes(entry.id) ? entry.id : null };
  });
  const items: FilePreviewItem[] = cells.flatMap(({ id, name }) => (
    id ? [{ key: `reply:${session}:${id}`, name, size: 0, isImage: true, target: { kind: "chat_attachment" as const, session, id } }] : []
  ));
  return (
    <div className={cn("my-1.5", !single && "grid grid-cols-[repeat(auto-fit,minmax(min(150px,100%),1fr))] gap-3")}>
      {cells.map(({ alt, src, name, known, id }, i) => {
        if (!id && (known || !images.pending)) {
          return (
            <div key={i} className="min-w-0 space-y-1.5">
              {known && <ExpiredImage className={single ? "h-24 w-40" : "aspect-[16/10] w-full"} />}
              <LocalFileChip path={src} label={alt} />
            </div>
          );
        }
        return (
          <figure key={i} className={cn("min-w-0", single && "max-w-[480px]")}>
            {id ? (
              <Picture
                url={attachmentUrl(session, id)} name={name} single={single}
                onOpen={() => filePreviewBus.open({ items, index: cells.slice(0, i).filter((c) => c.id).length })}
                onFail={() => setFailed((prev) => [...prev, id])}
              />
            ) : (
              <div role="img" aria-label={name} className={cn(BOX, "flex items-center justify-center text-ink-muted")}><ImageIcon className="h-5 w-5" aria-hidden="true" /></div>
            )}
            {alt.trim() && <figcaption className="mt-1 text-xs text-ink-muted wrap-anywhere">{name}</figcaption>}
          </figure>
        );
      })}
    </div>
  );
}
