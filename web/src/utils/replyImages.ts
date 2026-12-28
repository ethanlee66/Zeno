import { getFileExtension, isLikelyLocalFilePath } from "./localFile";

/** A picture a line of a reply refers to; `src` is the link target as written, without the angle brackets around it. */
export interface LinePicture { alt: string; src: string; }
export interface PictureLine { text: string; images: LinePicture[]; }

const PICTURE_EXTS = new Set(["png", "jpg", "jpeg", "gif", "webp"]);
const LOCAL_START = String.raw`(?:file:\/\/|\/|~\/|[A-Za-z]:[\\/])`;
const LOCAL_TARGET = String.raw`(<${LOCAL_START}[^>\n]+>|${LOCAL_START}(?:[^()\n]|\([^()\n]*\))+)`;
const CODE_OR_IMAGE_RE = new RegExp(String.raw`\x60+[^\x60]+\x60+|!\[([^\]\n]*)\]\(${LOCAL_TARGET}\)`, "g");
const LINK_RE = new RegExp(String.raw`\[([^\]\n]+)\]\(${LOCAL_TARGET}\)`, "y");
const LABEL_RE = /^[^[\]]*[:：]\*{0,2}(?=\s*\[)/; // i18n-ignore: full-width punctuation in AI-written text
const BETWEEN_RE = /[\s|｜、，,/·]+/y; // i18n-ignore: full-width punctuation in AI-written text

function pictureOf(alt: string, target: string): LinePicture | null {
  const src = target.startsWith("<") ? target.slice(1, -1) : target;
  return isLikelyLocalFilePath(src, true) && PICTURE_EXTS.has(getFileExtension(src)) ? { alt, src } : null;
}

/** `![alt](local picture)` anywhere in the line, outside inline code. */
function takeImages(line: string): PictureLine | null {
  const images: LinePicture[] = [];
  let text = "", pos = 0;
  for (const m of line.matchAll(CODE_OR_IMAGE_RE)) {
    const picture = m[2] ? pictureOf(m[1], m[2]) : null;
    if (!picture) continue;
    images.push(picture);
    text += line.slice(pos, m.index);
    pos = m.index + m[0].length;
    if (!text || /\s$/.test(text)) while (/\s/.test(line[pos] ?? "")) pos++;
  }
  return images.length ? { text: (text + line.slice(pos)).trim(), images } : null;
}

/** A line of nothing but links to local pictures, behind a label ending with a colon or on their own. */
function takeLinks(line: string): PictureLine | null {
  const s = line.trim(), images: LinePicture[] = [];
  const text = LABEL_RE.exec(s)?.[0] ?? "";
  let pos = text.length;
  while (/\s/.test(s[pos] ?? "")) pos++;
  for (;;) {
    LINK_RE.lastIndex = pos;
    const m = LINK_RE.exec(s);
    const picture = m && pictureOf(m[1], m[2]);
    if (!picture) return null;
    images.push(picture);
    pos = LINK_RE.lastIndex;
    if (pos === s.length) return { text, images };
    BETWEEN_RE.lastIndex = pos;
    if (!BETWEEN_RE.test(s)) return null;
    pos = BETWEEN_RE.lastIndex;
  }
}

/** The local pictures to show below a line of a reply, and the text that stays; null when the line stays as written. */
export const pictureLine = (line: string): PictureLine | null => (line.includes("](") ? takeImages(line) ?? takeLinks(line) : null);
