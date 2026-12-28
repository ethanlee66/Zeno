import { Fragment, memo, useMemo } from "react";
import { AlertTriangle, Check, CheckCircle2, XCircle } from "lucide-react";
import { pictureLine, type LinePicture } from "../utils/replyImages";
import { renderInlineRich, stripMarkdownToPlain } from "../utils/richText";
import { isShownPicture, ReplyPictures, type ReplyImages } from "./ReplyPictures";

interface MarkdownBodyProps {
  markdown: string; onMessageId?: (id: string) => void; className?: string; depth?: number;
  /** Static, non-interactive render (image export): no link/file/message-id buttons, no scroll containers. */
  plain?: boolean;
  /** Card-sized render: h1–h3 at text-sm semibold, checked task items without strikethrough (a done item, not a cancelled one). */
  compact?: boolean;
  /** Shows the local pictures of a reply below their lines (not in tables and headings); keep the object stable. */
  images?: ReplyImages;
}

const HR_RE = /^(?:-\s*){3,}$|^(?:\*\s*){3,}$|^(?:_\s*){3,}$/;
const FENCE_RE = /^(`{3,}|~{3,})(.*)$/;
const DELIM_CELL_RE = /^:?-{1,}:?$/;
const UL_RE = /^(\s*)[-*+]\s+(.*)$/;
const OL_RE = /^(\s*)(\d+)\.\s+(.*)$/;
const TASK_RE = /^\[([ xX])\]\s+(.*)$/;
const STATUS_EMOJI_RE = /^(\u2705|\u2611\uFE0F?|\u26A0\uFE0F?|\u274C)\s*(.*)$/;
const BR_RE = /<br\s*\/?>/gi;

type TableAlign = "left" | "center" | "right" | undefined;
type ItemStatus = "done" | "warn" | "fail";
interface ListItem { text: string; checked?: boolean; status?: ItemStatus; children?: ListBlock[]; }
type ListBlock = { type: "ul"; start: 1; items: ListItem[] } | { type: "ol"; start: number; items: ListItem[] };
type Block =
  | { type: "code"; lang: string; text: string }
  | { type: "heading"; level: number; text: string }
  | { type: "hr" }
  | { type: "blockquote"; text: string }
  | { type: "table"; headers: string[]; aligns: TableAlign[]; rows: string[][] }
  | ListBlock
  | { type: "p"; text: string };

const indentOf = (s: string) => s.replace(/\t/g, "  ").length;
const leadingIndent = (line: string) => indentOf(line.match(/^(\s*)/)?.[1] ?? "");

function parseLeadingStatus(rest: string): { text: string; status?: ItemStatus } {
  const m = rest.match(STATUS_EMOJI_RE);
  if (!m) return { text: rest };
  const raw = m[1];
  const status: ItemStatus = raw.startsWith("\u26A0")
    ? "warn"
    : raw.startsWith("\u274C")
      ? "fail"
      : "done";
  return { text: m[2].trim(), status };
}

interface MatchedListLine {
  indent: number;
  type: "ul" | "ol";
  start: number;
  text: string;
  checked?: boolean;
  status?: ItemStatus;
}

function matchListLine(line: string): MatchedListLine | null {
  const ul = line.match(UL_RE);
  if (ul) {
    const rest = ul[2].trim(), task = rest.match(TASK_RE);
    if (task) {
      return { indent: indentOf(ul[1]), type: "ul" as const, start: 1, text: task[2].trim(), checked: task[1].toLowerCase() === "x" };
    }
    const st = parseLeadingStatus(rest);
    return { indent: indentOf(ul[1]), type: "ul" as const, start: 1, text: st.text, ...(st.status ? { status: st.status } : {}) };
  }
  const ol = line.match(OL_RE);
  if (!ol) return null;
  const st = parseLeadingStatus(ol[3].trim());
  return { indent: indentOf(ol[1]), type: "ol" as const, start: Number(ol[2]), text: st.text, ...(st.status ? { status: st.status } : {}) };
}

function splitTableRow(line: string): string[] {
  const s = line.trim(), cells: string[] = [];
  let cur = "", inCode = false;
  for (let i = 0; i < s.length; i++) {
    const ch = s[i];
    if (ch === "\\" && s[i + 1] === "|") { cur += "|"; i++; }
    else if (ch === "`") { inCode = !inCode; cur += ch; }
    else if (ch === "|" && !inCode) { cells.push(cur.trim()); cur = ""; }
    else cur += ch;
  }
  cells.push(cur.trim());
  if (s.startsWith("|")) cells.shift();
  if (s.endsWith("|") && !s.endsWith("\\|")) cells.pop();
  return cells;
}

function isTableStart(lines: string[], idx: number): { headers: string[]; aligns: TableAlign[] } | null {
  if (idx + 1 >= lines.length || !lines[idx].includes("|") || !lines[idx + 1].includes("|")) return null;
  const delim = splitTableRow(lines[idx + 1]);
  if (!delim.length || !delim.every((c) => DELIM_CELL_RE.test(c))) return null;
  const headers = splitTableRow(lines[idx]);
  if (headers.length !== delim.length) return null;
  return { headers, aligns: delim.map((c) => (c.startsWith(":") && c.endsWith(":") ? "center" : c.endsWith(":") ? "right" : c.startsWith(":") ? "left" : undefined)) };
}

const isBlockStart = (lines: string[], idx: number) => {
  const t = lines[idx].trim();
  return !t || FENCE_RE.test(t) || /^#{1,6}\s+/.test(t) || HR_RE.test(t) || /^>\s?/.test(t) || Boolean(isTableStart(lines, idx)) || Boolean(matchListLine(lines[idx]));
};

function parseList(lines: string[], startIdx: number): { block: ListBlock; nextIdx: number } {
  const first = matchListLine(lines[startIdx])!;
  const block: ListBlock = first.type === "ol" ? { type: "ol", start: first.start, items: [] } : { type: "ul", start: 1, items: [] };
  let i = startIdx;
  while (i < lines.length && lines[i].trim()) {
    const m = matchListLine(lines[i]);
    if (!m) {
      if (block.items.length && leadingIndent(lines[i]) > first.indent && !isBlockStart(lines, i)) {
        block.items[block.items.length - 1].text += `\n${lines[i].trim()}`; i++; continue;
      }
      break;
    }
    if (m.indent < first.indent) break;
    if (m.indent === first.indent) {
      if (m.type !== block.type) break;
      block.items.push({
        text: m.text,
        ...(m.checked !== undefined ? { checked: m.checked } : {}),
        ...(m.status !== undefined ? { status: m.status } : {}),
      });
      i++;
      continue;
    }
    if (!block.items.length) break;
    const child = parseList(lines, i), parent = block.items[block.items.length - 1];
    parent.children = parent.children ? [...parent.children, child.block] : [child.block];
    i = child.nextIdx;
  }
  return { block, nextIdx: i };
}

const renderSplitRich = (text: string, sep: string | RegExp, onMessageId?: (id: string) => void, trim = false, plain = false) =>
  text.split(sep).map((part, k) => <Fragment key={k}>{k > 0 && <br />}{renderInlineRich(trim ? part.trim() : part, onMessageId, 0, plain)}</Fragment>);

type LinePart = { type: "text"; text: string } | { type: "pictures"; pictures: LinePicture[] };

/** Marks and separators that stood around pictures say nothing without them. */
const LEFTOVER_RE = /^[\s*_~|｜、，,/·]*$/; // i18n-ignore: full-width punctuation in AI-written text

/** Lines of text and, below each, the pictures it refers to; null when there is none to show. */
function splitPictures(text: string, images?: ReplyImages): LinePart[] | null {
  if (!images) return null;
  const parts: LinePart[] = [];
  for (const line of text.split("\n")) {
    const found = pictureLine(line);
    const shown = found?.images.some((p) => isShownPicture(images, p)) ? found : null;
    const kept = !shown ? line : LEFTOVER_RE.test(shown.text) ? "" : shown.text, last = parts.at(-1);
    if (kept || !shown) {
      if (last?.type === "text") last.text += `\n${kept}`;
      else parts.push({ type: "text", text: kept });
    }
    if (!shown) continue;
    const group = parts.at(-1);
    if (group?.type === "pictures") group.pictures.push(...shown.images);
    else parts.push({ type: "pictures", pictures: [...shown.images] });
  }
  return parts.some((p) => p.type === "pictures") ? parts : null;
}

const renderParts = (parts: LinePart[], images: ReplyImages, onMessageId?: (id: string) => void) =>
  parts.map((p, i) => (p.type === "pictures" ? <ReplyPictures key={i} pictures={p.pictures} images={images} /> : <div key={i}>{renderSplitRich(p.text, "\n", onMessageId)}</div>));

/** Paragraphs that hold nothing but pictures become one, so their pictures share a grid. */
function joinPictureParagraphs(blocks: Block[], images: ReplyImages): Block[] {
  const onlyPictures = (b: Block | undefined): b is Extract<Block, { type: "p" }> =>
    b?.type === "p" && Boolean(splitPictures(b.text, images)?.every((p) => p.type === "pictures"));
  const out: Block[] = [];
  for (const b of blocks) {
    const last = out.at(-1);
    if (onlyPictures(b) && onlyPictures(last)) out[out.length - 1] = { type: "p", text: `${last.text}\n${b.text}` };
    else out.push(b);
  }
  return out;
}

function StatusMarker({ status }: { status: ItemStatus }) {
  if (status === "warn") return <AlertTriangle className="mt-[4px] h-3.5 w-3.5 shrink-0 text-amber-600" aria-hidden="true" />;
  if (status === "fail") return <XCircle className="mt-[4px] h-3.5 w-3.5 shrink-0 text-rose-600" aria-hidden="true" />;
  return <CheckCircle2 className="mt-[4px] h-3.5 w-3.5 shrink-0 text-emerald-600" aria-hidden="true" />;
}

function renderListBlock(block: ListBlock, onMessageId?: (id: string) => void, key?: number, nested = false, plain = false, compact = false, images?: ReplyImages) {
  const itemText = (text: string) => {
    const parts = splitPictures(text, images);
    return parts && images ? renderParts(parts, images, onMessageId) : renderSplitRich(text, "\n", onMessageId, false, plain);
  };
  const Tag = block.type === "ol" ? "ol" : "ul";
  const hasCustomLead = block.type === "ul" && block.items.some((it) => it.checked !== undefined || it.status !== undefined);
  return (
    <Tag key={key} {...(block.type === "ol" ? { start: block.start } : {})} className={`space-y-1.5 ${hasCustomLead ? "pl-0.5" : "pl-4"} ${nested ? "mt-1.5" : ""}`}>
      {block.items.map((it, j) =>
        it.checked !== undefined ? (
          <li key={j} className="list-none break-words">
            <div className="flex items-start gap-2">
              <span aria-hidden="true" className={`mt-[3px] inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded border ${it.checked ? "border-brand bg-brand text-on-brand" : "border-stone-300 bg-white"}`}>
                {it.checked && <Check className="h-2.5 w-2.5 stroke-[3]" />}
              </span>
              <div className={`min-w-0 flex-1 ${it.checked && !compact ? "text-stone-400 line-through" : ""}`}>{itemText(it.text)}</div>
            </div>
            {it.children && <div className="pl-5">{it.children.map((ch, cIdx) => renderListBlock(ch, onMessageId, cIdx, true, plain, compact, images))}</div>}
          </li>
        ) : block.type === "ul" && it.status !== undefined ? (
          <li key={j} className="list-none break-words">
            <div className="flex items-start gap-2">
              <StatusMarker status={it.status} />
              <div className="min-w-0 flex-1">{itemText(it.text)}</div>
            </div>
            {it.children && <div className="pl-5">{it.children.map((ch, cIdx) => renderListBlock(ch, onMessageId, cIdx, true, plain, compact, images))}</div>}
          </li>
        ) : (
          <li key={j} className={`${block.type === "ol" ? "list-decimal" : "list-disc"} break-words marker:text-stone-400`}>
            {itemText(it.text)}
            {it.children?.map((ch, cIdx) => renderListBlock(ch, onMessageId, cIdx, true, plain, compact, images))}
          </li>
        ),
      )}
    </Tag>
  );
}

const alignCls = (a: TableAlign) => (a === "center" ? "text-center" : a === "right" ? "text-right" : "text-left");

/** Approximate display width in half-width (ASCII) units; CJK / full-width chars count as 2. */
function visualWidth(raw: string): number {
  let max = 0;
  for (const seg of raw.split(BR_RE)) {
    const plain = stripMarkdownToPlain(seg);
    let w = 0;
    if (plain) {
      for (const ch of plain) w += (ch.codePointAt(0) ?? 0) > 0x7f ? 2 : 1;
    } else if (seg.trim()) {
      w = 6;
    }
    if (w > max) max = w;
  }
  return max;
}

/** Per-column sizing so wide Markdown tables scroll horizontally instead of crushing CJK columns to 1 char/line. */
function columnSizing(headers: string[], rows: string[][]): Array<{ thInner: string; td: string }> {
  return headers.map((h, c) => {
    const headW = visualWidth(h);
    let bodyW = 0;
    for (const r of rows) {
      const w = visualWidth(r[c] ?? "");
      if (w > bodyW) bodyW = w;
    }
    const minW = bodyW > 56 ? "min-w-60" : bodyW > 30 ? "min-w-48" : bodyW > 14 ? "min-w-36" : "";
    const headWrap = headW <= 24 ? "whitespace-nowrap" : "min-w-32";
    return {
      thInner: [headWrap, minW].filter(Boolean).join(" "),
      td: bodyW <= 14 ? "whitespace-nowrap tabular-nums" : "break-words",
    };
  });
}

function parseMarkdownBlocks(markdown: string): Block[] {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  const blocks: Block[] = [];
  for (let i = 0; i < lines.length; ) {
    const trimmed = lines[i].trim();
    if (!trimmed) { i++; continue; }
    const fence = trimmed.match(FENCE_RE);
    if (fence) {
      const closeRe = new RegExp(`^${fence[1][0]}{${fence[1].length},}\\s*$`), codeLines: string[] = [];
      for (i++; i < lines.length && !closeRe.test(lines[i].trim()); i++) codeLines.push(lines[i]);
      if (i < lines.length) i++;
      blocks.push({ type: "code", lang: fence[2].trim(), text: codeLines.join("\n") });
      continue;
    }
    const h = trimmed.match(/^(#{1,6})\s+(.+)$/);
    if (h) { blocks.push({ type: "heading", level: h[1].length, text: h[2] }); i++; continue; }
    if (HR_RE.test(trimmed)) { blocks.push({ type: "hr" }); i++; continue; }
    if (/^>\s?/.test(trimmed)) {
      const q: string[] = [];
      for (; i < lines.length && /^>\s?/.test(lines[i].trim()); i++) q.push(lines[i].trim().replace(/^>\s?/, ""));
      blocks.push({ type: "blockquote", text: q.join("\n") });
      continue;
    }
    const ts = isTableStart(lines, i);
    if (ts) {
      const rows: string[][] = [];
      for (i += 2; i < lines.length; i++) {
        const t = lines[i].trim();
        if (!t || !lines[i].includes("|") || FENCE_RE.test(t) || /^#{1,6}\s+/.test(t) || HR_RE.test(t)) break;
        const raw = splitTableRow(lines[i]);
        rows.push(ts.headers.map((_, c) => raw[c] ?? ""));
      }
      blocks.push({ type: "table", ...ts, rows });
      continue;
    }
    if (matchListLine(lines[i])) { const { block, nextIdx } = parseList(lines, i); blocks.push(block); i = nextIdx; continue; }
    const para: string[] = [trimmed];
    for (i++; i < lines.length && !isBlockStart(lines, i); i++) para.push(lines[i].trim());
    blocks.push({ type: "p", text: para.join("\n") });
  }
  return blocks;
}

function sameListItems(a: ListItem[], b: ListItem[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const x = a[i], y = b[i];
    if (x.text !== y.text || x.checked !== y.checked || x.status !== y.status) return false;
    const xc = x.children, yc = y.children;
    if (Boolean(xc) !== Boolean(yc)) return false;
    if (xc && yc) {
      if (xc.length !== yc.length) return false;
      for (let j = 0; j < xc.length; j++) if (!sameBlock(xc[j], yc[j])) return false;
    }
  }
  return true;
}

function sameBlock(a: Block, b: Block): boolean {
  if (a === b) return true;
  if (a.type !== b.type) return false;
  switch (a.type) {
    case "hr": return true;
    case "p":
    case "blockquote": return a.text === (b as typeof a).text;
    case "code": return a.lang === (b as typeof a).lang && a.text === (b as typeof a).text;
    case "heading": return a.level === (b as typeof a).level && a.text === (b as typeof a).text;
    case "ul":
    case "ol": {
      const bb = b as ListBlock;
      return a.start === bb.start && sameListItems(a.items, bb.items);
    }
    case "table": {
      const bb = b as Extract<Block, { type: "table" }>;
      if (a.headers.length !== bb.headers.length || a.rows.length !== bb.rows.length) return false;
      for (let c = 0; c < a.headers.length; c++) {
        if (a.headers[c] !== bb.headers[c] || a.aligns[c] !== bb.aligns[c]) return false;
      }
      for (let r = 0; r < a.rows.length; r++) {
        const ar = a.rows[r], br = bb.rows[r];
        if (ar.length !== br.length) return false;
        for (let c = 0; c < ar.length; c++) if (ar[c] !== br[c]) return false;
      }
      return true;
    }
  }
}

interface MarkdownBlockProps {
  block: Block;
  onMessageId?: (id: string) => void;
  depth: number;
  plain: boolean;
  compact: boolean;
  images?: ReplyImages;
}

const MarkdownBlock = memo(function MarkdownBlock({ block: b, onMessageId, depth, plain, compact, images }: MarkdownBlockProps) {
  if (b.type === "code") return (
    <pre className={`${plain ? "whitespace-pre-wrap break-words" : "overflow-x-auto"} rounded-lg bg-stone-900 px-3 py-2.5 font-mono text-xs leading-relaxed text-stone-100`}>
      {b.lang && <div className="mb-1 text-2xs uppercase tracking-wider text-stone-400">{b.lang}</div>}
      <code>{b.text}</code>
    </pre>
  );
  if (b.type === "heading") return (
    <div className={compact && b.level <= 3 ? "pt-1 text-sm font-semibold text-stone-900" : b.level <= 2 ? "pt-1.5 text-base font-semibold text-stone-900" : b.level === 3 ? "pt-1 text-sm font-semibold text-stone-900" : "pt-0.5 text-sm font-medium text-stone-800"}>
      {renderInlineRich(b.text, onMessageId, 0, plain)}
    </div>
  );
  if (b.type === "hr") return <hr className="my-3 h-px border-0 bg-stone-200/90" />;
  if (b.type === "blockquote") return (
    <blockquote className="rounded-r-md border-l-2 border-stone-300 bg-stone-50/70 py-1.5 pl-3 pr-2.5 text-stone-600">
      {depth < 3 ? <MarkdownBody markdown={b.text} onMessageId={onMessageId} className="text-stone-600" depth={depth + 1} plain={plain} compact={compact} images={images} /> : <p className="break-words">{renderSplitRich(b.text, "\n", onMessageId, false, plain)}</p>}
    </blockquote>
  );
  if (b.type === "table") {
    const cols = plain ? null : columnSizing(b.headers, b.rows);
    return (
      <div className={`${plain ? "overflow-hidden" : "overflow-x-auto overscroll-x-contain"} rounded-lg border border-stone-200/90 bg-white`}>
        <table className="w-full border-collapse text-sm leading-[1.6]">
          <thead className="border-b border-stone-200/90 bg-stone-50/90">
            <tr>
              {b.headers.map((hc, c) => (
                <th key={c} className={`border-r border-stone-200/70 px-3 py-2 align-top font-semibold text-stone-800 last:border-r-0 ${alignCls(b.aligns[c])}`}>
                  {cols ? <div className={cols[c].thInner}>{renderSplitRich(hc, BR_RE, onMessageId, true, plain)}</div> : renderSplitRich(hc, BR_RE, onMessageId, true, plain)}
                </th>
              ))}
            </tr>
          </thead>
          <tbody className="divide-y divide-stone-200/70 bg-white">
            {b.rows.map((row, r) => (
              <tr key={r} className="hover:bg-stone-50/50">
                {row.map((cell, c) => (
                  <td key={c} className={`border-r border-stone-200/70 px-3 py-2 align-top text-stone-700 last:border-r-0 ${cols ? cols[c].td : "break-words"} ${alignCls(b.aligns[c])}`}>
                    {renderSplitRich(cell, BR_RE, onMessageId, true, plain)}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    );
  }
  if (b.type === "ul" || b.type === "ol") return renderListBlock(b, onMessageId, undefined, false, plain, compact, images);
  const parts = splitPictures(b.text, images);
  if (parts && images) return <div className="break-words">{renderParts(parts, images, onMessageId)}</div>;
  return <p className="break-words">{renderSplitRich(b.text, "\n", onMessageId, false, plain)}</p>;
}, (prev, next) =>
  prev.depth === next.depth &&
  prev.plain === next.plain &&
  prev.compact === next.compact &&
  prev.images === next.images &&
  prev.onMessageId === next.onMessageId &&
  sameBlock(prev.block, next.block)
);

export const MarkdownBody = memo(function MarkdownBody({ markdown, onMessageId, className = "", depth = 0, plain = false, compact = false, images }: MarkdownBodyProps) {
  const pictures = plain ? undefined : images;
  const blocks = useMemo(() => {
    const parsed = parseMarkdownBlocks(markdown);
    return pictures ? joinPictureParagraphs(parsed, pictures) : parsed;
  }, [markdown, pictures]);

  return (
    <div className={`min-w-0 space-y-2.5 text-sm leading-[1.7] text-stone-700 ${className}`}>
      {blocks.map((b, idx) => (
        <MarkdownBlock key={idx} block={b} onMessageId={onMessageId} depth={depth} plain={plain} compact={compact} images={pictures} />
      ))}
    </div>
  );
});
