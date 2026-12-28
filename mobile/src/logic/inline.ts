/** Bold, code and links inside a line of markdown, read as the console does. */

export interface Piece {
  text: string;
  bold?: boolean;
  italic?: boolean;
  strike?: boolean;
  code?: boolean;
  /** Always https. */
  url?: string;
}

/** The site an address leads to; `null` for anything the app does not open, also when the site could be misread. */
export function siteOf(url: string): string | null {
  const m = /^https:\/\/([^/?#\s]+)(?:[/?#]\S*)?$/i.exec(url);
  const site = m?.[1];
  return !site || /[@\\]/.test(site) ? null : site;
}
export const cleanUrl = (raw: string): string => raw.replace(/[。，；、)）\]"'`]+$/, "");

const LOCAL = String.raw`(?:file:\/\/|\/|~\/|[A-Za-z]:[\\/])`;
const TARGET = String.raw`(?:https?:\/\/[^\s)]+|<${LOCAL}[^>\n]+>|${LOCAL}(?:[^()\n]|\([^()\n]*\))+)`;
export const MD_LINK = String.raw`\[[^\]\n]+\]\(${TARGET}\)`;
/** Reads like a link. Those that are shown as pictures are taken out before, see `replyImages.ts`. */
const MD_IMAGE = String.raw`!\[[^\]\n]*\]\(${TARGET}\)`;
/** Its first group is the label. */
export const LABELS = new RegExp(String.raw`\[([^\]\n]+)\]\(${TARGET}\)`, "g");

const CODE = String.raw`\x60[^\x60\n]+\x60`;
const BOLD = String.raw`\*\*(?!\s)[^\n]+?\*\*`;
const STRIKE = String.raw`~~(?!\s)[^~\n]+~~`;
/** Not `*.ts,*.md` and not `2 * 3 * 4`. */
const ITALIC = String.raw`(?<![\w*])\*(?![\s*.,/])[^*\n]+(?<!\s)\*(?![\w*.])`;
/** Chinese punctuation after an address is never part of it. */
const ADDRESS = String.raw`https?:\/\/[^\s)\]\x60*|（）【】《》「」“”。，；、！？]+`;
const INLINE = new RegExp(`(${MD_IMAGE}|${MD_LINK}|${CODE}|${BOLD}|${STRIKE}|${ITALIC}|${ADDRESS})`);
/** For text that is approved: only what cannot hide anything. */
const EXACT = new RegExp(`(${CODE}|${BOLD})`);

const wrapped = (part: string, mark: string): boolean =>
  part.length > 2 * mark.length && part.startsWith(mark) && part.endsWith(mark);

/** The last part of a local address, as written in a link. */
export function fileName(target: string): string {
  let path = target.replace(/^<|>$/g, "");
  if (/^file:/i.test(path)) {
    try {
      path = decodeURIComponent(path);
    } catch {
      // Not encoded after all.
    }
  }
  return path.split(/[\\/]/).findLast(Boolean) ?? path;
}

function linkOf(part: string): Piece[] | null {
  const link = /^!?\[([^\]\n]*)\]\((.+)\)$/.exec(part);
  if (!link?.[2]) return null;
  const url = cleanUrl(link[2]);
  const text = link[1]?.replace(/\*\*|`/g, "") || (/^http/i.test(url) ? "" : fileName(link[2]));
  if (!text) return [siteOf(url) ? { text: url, url } : { text: url }];
  if (siteOf(url)) return [{ text, url }];
  return [{ text: /^http/i.test(url) ? `${text} ${url}` : text }];
}

function pieceOf(part: string, exact: boolean): Piece[] {
  const inside = (length: number, look: Partial<Piece>) =>
    inline(part.slice(length, -length), exact).map((p) => ({ ...p, ...look }));
  if (wrapped(part, "`")) {
    const text = part.slice(1, -1);
    return !exact && siteOf(text) ? [{ text, url: text }] : [{ text, code: true }];
  }
  if (wrapped(part, "**")) return inside(2, { bold: true });
  if (exact) return [{ text: part }];
  const link = linkOf(part);
  if (link) return link;
  if (wrapped(part, "~~")) return inside(2, { strike: true });
  if (wrapped(part, "*")) return inside(1, { italic: true });
  const url = cleanUrl(part);
  if (/^https:/i.test(part) && siteOf(url)) {
    const rest = part.slice(url.length);
    return rest ? [{ text: url, url }, { text: rest }] : [{ text: url, url }];
  }
  return [{ text: part }];
}

/** `exact`: links and everything unusual stay as they are written, so an address is never hidden behind its label. */
export const inline = (text: string, exact = false): Piece[] =>
  text
    .split(exact ? EXACT : INLINE)
    // What the pattern matched stands at the odd places.
    .flatMap((part, i) => (i % 2 ? pieceOf(part, exact) : [{ text: part }]))
    .filter((p) => p.text);
