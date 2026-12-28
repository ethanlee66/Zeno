/** Pictures on the computer that a reply refers to: which lines show them, and what the computer kept of them. */

import { fileName } from "./inline.ts";
import { list, obj, str } from "./model.ts";
import type { Block } from "./rich.ts";

/** What the computer kept for the reply. `id` null: the picture was gone by then. */
export interface StoredImage {
  /** The target of the link as it was written, without angle brackets. */
  src: string;
  id: string | null;
}
export const parseImages = (raw: unknown): StoredImage[] =>
  list(raw)
    .map(obj)
    .filter((i) => str(i.src))
    .map((i) => ({ src: str(i.src), id: str(i.id) || null }));

/** `pending`: the reply is still being written, so a picture it names may yet come. */
export interface ReplyImages {
  session: string;
  list: StoredImage[];
  pending: boolean;
}
export const sameList = (a: readonly StoredImage[], b: readonly StoredImage[]): boolean =>
  a === b || (a.length === b.length && a.every((x, i) => x.src === b[i]?.src && x.id === b[i]?.id));
export const sameImages = (a: ReplyImages | undefined, b: ReplyImages | undefined): boolean =>
  a === b || (!!a && !!b && a.session === b.session && a.pending === b.pending && sameList(a.list, b.list));

export interface LineImage {
  alt: string;
  src: string;
}
export interface PictureLine {
  text: string;
  images: LineImage[];
}

const LOCAL = String.raw`(?:file:\/\/|\/(?!\/)|~\/|[A-Za-z]:[\\/])`;
const TARGET = String.raw`(<${LOCAL}[^>\n]+>|${LOCAL}(?:[^()\n]|\([^()\n]*\))+)`;
const CODE_OR_IMAGE = new RegExp(String.raw`\x60+[^\x60]+\x60+|!\[([^\]\n]*)\]\(${TARGET}\)`, "g");
const LINK = new RegExp(String.raw`\[([^\]\n]+)\]\(${TARGET}\)`, "y");
const LABEL = /^[^[\]]*[:：]\*{0,2}(?=\s*\[)/;
const BETWEEN = /[\s|｜、，,/·]+/y;

function imageOf(alt: string, target: string): LineImage | null {
  const src = target.startsWith("<") ? target.slice(1, -1) : target;
  return /\.(?:png|jpe?g|gif|webp)$/i.test(src) ? { alt, src } : null;
}

/** `![alt](picture)` anywhere outside inline code. */
function takeImages(line: string): PictureLine | null {
  const images: LineImage[] = [];
  let text = "";
  let at = 0;
  for (const m of line.matchAll(CODE_OR_IMAGE)) {
    const image = m[2] ? imageOf(m[1] ?? "", m[2]) : null;
    if (!image) continue;
    images.push(image);
    text += line.slice(at, m.index);
    at = m.index + m[0].length;
    if (!text || /\s$/.test(text)) while (/\s/.test(line[at] ?? "")) at++;
  }
  return images.length ? { text: (text + line.slice(at)).trim(), images } : null;
}

/** Nothing but links to pictures, with or without a label in front. */
function takeLinks(raw: string): PictureLine | null {
  const line = raw.trim();
  const text = LABEL.exec(line)?.[0] ?? "";
  const images: LineImage[] = [];
  let at = line.length - line.slice(text.length).trimStart().length;
  for (;;) {
    LINK.lastIndex = at;
    const m = LINK.exec(line);
    const image = m?.[1] && m[2] ? imageOf(m[1], m[2]) : null;
    if (!image) return null;
    images.push(image);
    at = LINK.lastIndex;
    if (at === line.length) return { text, images };
    BETWEEN.lastIndex = at;
    if (!BETWEEN.test(line)) return null;
    at = BETWEEN.lastIndex;
  }
}

/** The pictures to show below a line and the text that stays; `null`: the line stays as it is written.
 *  The same rules as in the console, see `web/tests/shared/reply-images.json`. */
export const pictureLine = (line: string): PictureLine | null =>
  line.includes("](") ? (takeImages(line) ?? takeLinks(line)) : null;

export const imageName = ({ alt, src }: LineImage): string => alt || fileName(src);

/** Marks and separators that stood around pictures say nothing without them. */
const LEFTOVER = /^[\s*_~|｜、，,/·]*$/;
/** As `pictureLine`, for what is known of the pictures: one that will not come stays in the text by its name. */
export function shownLine(line: string, { list: known, pending }: ReplyImages): PictureLine | null {
  const found = pictureLine(line);
  if (!found) return null;
  const isKnown = (i: LineImage) => pending || known.some((k) => k.src === i.src);
  const images = found.images.filter(isKnown);
  if (!images.length) return null;
  const names = found.images.filter((i) => !isKnown(i)).map(imageName);
  const text = LEFTOVER.test(found.text) ? "" : found.text;
  return { text: [text, ...names].filter(Boolean).join(" "), images };
}

export interface Shots {
  kind: "pictures";
  images: LineImage[];
}
/** Takes the pictures out of the text blocks. Those of lines with nothing else stand together with the ones before. */
export function withPictures(blocks: Block[], stored: ReplyImages): (Block | Shots)[] {
  const out: (Block | Shots)[] = [];
  for (const block of blocks) {
    if (block.kind !== "text") {
      out.push(block);
      continue;
    }
    let text: string[] = [];
    const flush = () => {
      if (text.length) out.push({ kind: "text", text: text.join("\n") });
      text = [];
    };
    for (const line of block.text.split("\n")) {
      const found = shownLine(line, stored);
      if (!found) {
        text.push(line);
        continue;
      }
      if (found.text) text.push(found.text);
      flush();
      const last = out.at(-1);
      if (last?.kind === "pictures") last.images.push(...found.images);
      else out.push({ kind: "pictures", images: [...found.images] });
    }
    flush();
  }
  return out;
}
