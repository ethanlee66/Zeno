import { useState, type ReactNode } from "react";
import { ExternalLink, FileCode2, FileImage, FileSpreadsheet, FileText, FolderOpen, MessageSquareText } from "lucide-react";
import { toast } from "sonner";
import { Tooltip } from "../components/ui";
import { tr, useT } from "../i18n";
import {
  extractFileDisplayName,
  getFileExtension,
  isLikelyLocalFilePath,
  normalizeLocalFilePath,
  openLocalFile,
} from "./localFile";
import { SLACK_ID, WECHAT_ID_PREFIX } from "./messageIds";

export const cleanUrl = (raw: string): string => raw.replace(/[。，；、)）\]"'`]+$/, ""); // i18n-ignore: strips full-width punctuation from AI-written text

const INTERNAL_ID = String.raw`(?:om_[a-zA-Z0-9_]+|${WECHAT_ID_PREFIX}[0-9a-zA-Z_-]+|${SLACK_ID}|mail:[0-9a-f]{12})`;
const PAREN_IDS_RE = new RegExp(String.raw`[（(]\s*\x60?${INTERNAL_ID}\x60?(?:\s*[·•/,–-]\s*\x60?${INTERNAL_ID}\x60?)*\s*[）)]`, "g"); // i18n-ignore: strips full-width punctuation from AI-written text
const SEPARATED_ID_RE = new RegExp(String.raw`\s*[·•/–-]\s*\x60?${INTERNAL_ID}\x60?`, "g");
const BARE_ID_RE = new RegExp(String.raw`\s*\x60?${INTERNAL_ID}\x60?`, "g");

export const stripInternalIds = (text: string): string =>
  text
    .replace(PAREN_IDS_RE, "").replace(SEPARATED_ID_RE, "").replace(BARE_ID_RE, "")
    .replace(/\s*[·•/]\s*(?=[）)]|$)/g, "").replace(/[（(]\s*[）)]/g, "").replace(/\s{2,}/g, " ").trim(); // i18n-ignore: strips full-width punctuation from AI-written text

export const stripMetaTokens = (text: string): string =>
  stripInternalIds(
    text
      .replace(/[（(]\s*(?:对应\s*)?`?(?:due|snooze|status)\s*[:：]\s*(?:\d{4}-\d{2}-\d{2}(?:T\d{1,2}:\d{2})?|[A-Za-z_]+)`?(?:\s*[·•/,–-]\s*`?(?:due|snooze|status)\s*[:：]\s*(?:\d{4}-\d{2}-\d{2}(?:T\d{1,2}:\d{2})?|[A-Za-z_]+)`?)*\s*[）)]/gi, "") // i18n-ignore: strips full-width punctuation from AI-written text
      .replace(/\s*[·•/,]?\s*`?(?<![A-Za-z0-9_])(?:due|snooze|status)\s*[:：]\s*(?:\d{4}-\d{2}-\d{2}(?:T\d{1,2}:\d{2})?|[A-Za-z_]+)`?/gi, ""), // i18n-ignore: strips full-width punctuation from AI-written text
  ).replace(/[（(]\s*[）)]/g, "").replace(/\s+([。；，,.;!?])/g, "$1").replace(/\s{2,}/g, " ").trim(); // i18n-ignore: strips full-width punctuation from AI-written text

export const stripMarkdownToPlain = (text: string): string =>
  stripMetaTokens(text.replace(/!(?=\[[^\]\n]+\]\()/g, ""))
    .replace(/\[([^\]\n]+)\]\((?:https?:\/\/[^\s)]+|<(?:file:\/\/|\/|~\/|[A-Za-z]:[\\/])[^>\n]+>|(?:file:\/\/|\/|~\/|[A-Za-z]:[\\/])(?:[^()\n]|\([^()\n]*\))+)\)/g, "$1")
    .replace(/\*\*\*([^*]+)\*\*\*/g, "$1")
    .replace(/\*\*([^*]+)\*\*/g, "$1").replace(/~~([^~]+)~~/g, "$1")
    .replace(/(?<!\*)\*([^*\n]+)\*(?!\*)/g, "$1").replace(/`([^`]+)`/g, "$1")
    .replace(/(?:https?|file):\/\/[^\s)）]+/g, "").replace(/[：:]\s*$/, "").trim(); // i18n-ignore: strips full-width punctuation from AI-written text

export const MESSAGE_ID_RE = new RegExp(String.raw`^(${WECHAT_ID_PREFIX}\d+|om_[0-9a-z]+|${SLACK_ID}|mail:[0-9a-f]{12})$`);

const INLINE_TOKEN_RE =
  /(`https?:\/\/[^`]+`|`[^`]+`|(?:!\[[^\]\n]*\]|\[[^\]\n]+\])\(https?:\/\/[^\s)]+\)|(?:!\[[^\]\n]*\]|\[[^\]\n]+\])\(<(?:file:\/\/|\/|~\/|[A-Za-z]:[\\/])[^>\n]+>\)|(?:!\[[^\]\n]*\]|\[[^\]\n]+\])\((?:file:\/\/|\/|~\/|[A-Za-z]:[\\/])(?:[^()\n]|\([^()\n]*\))+\)|\*\*\*(?!\s)(?:(?!\*\*\*).)+?(?<!\s)\*\*\*|\*\*(?!\s)(?:(?!\*\*).)+?(?<!\s)\*\*|~~(?!\s)(?:(?!~~).)+?(?<!\s)~~|(?<!\*)\*(?!\s)[^*\n]+?(?<!\s)\*(?!\*)|https?:\/\/[^\s)）\]。，；]+|file:\/\/[^\s)）\]。，；]+|(?<![A-Za-z0-9_./:-])(?:\/(?:Users|Volumes|tmp|private|home)\/[^\s)）\]」』】，。；："'`<>]+|~\/[^\s)）\]」』】，。；："'`<>]+|[A-Za-z]:[\\/][^\s)）\]」』】，。；："'`<>]+))/g; // i18n-ignore: strips full-width punctuation from AI-written text

const MD_LOCAL_LINK_RE = /^!?\[([^\]\n]*)\]\((<(?:file:\/\/|\/|~\/|[A-Za-z]:[\\/])[^>\n]+>|(?:file:\/\/|\/|~\/|[A-Za-z]:[\\/])(?:[^()\n]|\([^()\n]*\))+)\)$/;

const EMPH: Array<[string, "strong" | "del" | "em", string]> = [
  ["***", "strong", "font-semibold italic text-stone-900"], ["**", "strong", "font-semibold text-stone-900"],
  ["~~", "del", "text-stone-400 line-through"], ["*", "em", "italic"],
];

const ExtLink = ({ href, label, breakAll = true }: { href: string; label?: ReactNode; breakAll?: boolean }) => (
  <a href={href} target="_blank" rel="noreferrer" onClick={(e) => e.stopPropagation()} className={`inline-flex items-center gap-0.5 ${breakAll ? "break-all" : "break-words"} font-medium text-blue-600 underline decoration-blue-300 underline-offset-2 hover:text-blue-700`}>
    {label ?? (href.length > 52 ? `${href.slice(0, 49)}…` : href)}
    <ExternalLink className="inline h-3 w-3 shrink-0" />
  </a>
);

const SHEET_EXTS = new Set(["xlsx", "xls", "csv", "tsv", "numbers"]);
const CODE_EXTS = new Set(["py", "ts", "tsx", "js", "jsx", "mjs", "cjs", "rs", "go", "java", "kt", "swift", "c", "cpp", "h", "json", "yaml", "yml", "toml", "sh", "zsh", "bash", "sql", "html", "css", "scss", "xml"]);
const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "heic"]);

function FileTypeIcon({ ext }: { ext: string }) {
  if (SHEET_EXTS.has(ext)) return <FileSpreadsheet className="h-3.5 w-3.5 shrink-0 text-emerald-600" />;
  if (CODE_EXTS.has(ext)) return <FileCode2 className="h-3.5 w-3.5 shrink-0 text-indigo-600" />;
  if (IMAGE_EXTS.has(ext)) return <FileImage className="h-3.5 w-3.5 shrink-0 text-amber-600" />;
  return <FileText className="h-3.5 w-3.5 shrink-0 text-blue-600" />;
}

export function LocalFileChip({ path, label }: { path: string; label?: string }) {
  const tx = useT().misc.richText;
  const [opening, setOpening] = useState(false);
  const displayName = extractFileDisplayName(path, label);
  const normalizedPath = normalizeLocalFilePath(path);
  const ext = getFileExtension(path);
  const isMac = typeof navigator !== "undefined" ? /mac/i.test(navigator.platform || navigator.userAgent) : true;
  const revealLabel = isMac ? tx.revealMac : tx.revealOther;

  const trigger = async (reveal: boolean) => {
    if (opening) return;
    setOpening(true);
    try {
      const res = await openLocalFile(path, reveal);
      if (!res.ok) toast.error(res.error || tx.openFailed);
    } finally {
      setOpening(false);
    }
  };

  return (
    <span className="group/file inline-flex max-w-full items-center align-baseline rounded-md border border-blue-200/80 bg-blue-50/90 text-blue-700 transition hover:border-blue-300/90 hover:bg-blue-100/80">
      <Tooltip content={tx.clickToOpen(normalizedPath)} className="max-w-md break-all">
        <button
          type="button"
          disabled={opening}
          aria-label={tx.openFile(displayName)}
          onClick={(e) => { e.stopPropagation(); void trigger(false); }}
          className="inline-flex min-w-0 items-center gap-1 rounded-l-md px-1.5 py-0.5 text-left text-[0.92em] font-medium leading-snug text-blue-700 transition hover:text-blue-900 disabled:opacity-60"
        >
          <FileTypeIcon ext={ext} />
          <span className="min-w-0 break-words">{displayName}</span>
        </button>
      </Tooltip>
      <Tooltip content={revealLabel}>
        <button
          type="button"
          disabled={opening}
          aria-label={`${revealLabel} ${displayName}`}
          onClick={(e) => { e.stopPropagation(); void trigger(true); }}
          className="inline-flex shrink-0 items-center justify-center self-stretch rounded-r-md border-l border-blue-200/75 px-1 text-blue-500/80 transition hover:bg-blue-200/50 hover:text-blue-800 disabled:opacity-60"
        >
          <FolderOpen className="h-3 w-3" />
        </button>
      </Tooltip>
    </span>
  );
}

// Non-interactive look-alikes for `plain` rendering (e.g. image export): no buttons, anchors or tooltips.
const shortHref = (href: string) => (href.length > 52 ? `${href.slice(0, 49)}…` : href);
const PlainLink = ({ label }: { label: ReactNode }) => <span className="wrap-anywhere font-medium text-blue-600 underline decoration-blue-300 underline-offset-2">{label}</span>;
const PlainFile = ({ path, label }: { path: string; label?: string }) => (
  <span className="inline-flex max-w-full items-center gap-1 rounded-md border border-blue-200/80 bg-blue-50/90 px-1.5 py-0.5 align-baseline text-xs font-medium leading-snug text-blue-700">
    <FileTypeIcon ext={getFileExtension(path)} />
    <span className="min-w-0 break-words">{extractFileDisplayName(path, label)}</span>
  </span>
);

/** `plain` renders links, file paths and message ids as static text (no handlers, tooltips or buttons). */
export function renderInlineRich(text: string, onMessageId?: (id: string) => void, depth = 0, plain = false): ReactNode {
  const nested = (inner: string) => (depth < 2 ? renderInlineRich(inner, onMessageId, depth + 1, plain) : inner);
  return text.split(INLINE_TOKEN_RE).map((part, idx) => {
    if (!part) return null;
    if (part.startsWith("`http://") || part.startsWith("`https://")) {
      const href = cleanUrl(part.slice(1, -1));
      return plain ? <PlainLink key={idx} label={shortHref(href)} /> : <ExtLink key={idx} href={href} />;
    }
    if (part.startsWith("`") && part.endsWith("`") && part.length >= 2) {
      const code = part.slice(1, -1);
      if (onMessageId && !plain && MESSAGE_ID_RE.test(code)) {
        return (
          <Tooltip key={idx} content={tr().misc.richText.viewContext(code)}>
            <button type="button" aria-label={tr().misc.richText.viewOriginal(code)} onClick={(e) => { e.stopPropagation(); onMessageId(code); }} className="inline-flex items-center gap-0.5 rounded border border-border-default bg-pill px-1.5 py-0.5 align-baseline text-2xs font-medium text-stone-600 transition hover:bg-pill-hover hover:text-stone-900">
              <MessageSquareText className="h-3 w-3 shrink-0" />{tr().misc.richText.original}
            </button>
          </Tooltip>
        );
      }
      if (isLikelyLocalFilePath(code, false)) {
        return plain ? <PlainFile key={idx} path={code} /> : <LocalFileChip key={idx} path={code} />;
      }
      return <code key={idx} className="mx-[1.5px] rounded-[5px] border border-stone-200/75 bg-stone-100/75 px-1.5 py-[1px] font-mono text-xs font-normal text-stone-700">{code}</code>;
    }
    // Image syntax gives the same link or chip as a link; a picture on the network is never loaded.
    if (/^!?\[/.test(part) && part.endsWith(")")) {
      const m = part.match(/^!?\[([^\]\n]*)\]\((https?:\/\/[^\s)]+)\)$/);
      if (m) {
        const href = cleanUrl(m[2]), label = m[1] ? nested(m[1]) : shortHref(href);
        return plain ? <PlainLink key={idx} label={label} /> : <ExtLink key={idx} href={href} label={label} breakAll={!m[1]} />;
      }
      const fm = part.match(MD_LOCAL_LINK_RE);
      if (fm && isLikelyLocalFilePath(fm[2], true)) {
        return plain ? <PlainFile key={idx} path={fm[2]} label={fm[1]} /> : <LocalFileChip key={idx} path={fm[2]} label={fm[1]} />;
      }
    }
    for (const [mark, Tag, cls] of EMPH) {
      if (part.startsWith(mark) && part.endsWith(mark) && part.length > mark.length * 2) return <Tag key={idx} className={cls}>{nested(part.slice(mark.length, -mark.length))}</Tag>;
    }
    if (part.startsWith("http://") || part.startsWith("https://")) {
      const href = cleanUrl(part);
      return <span key={idx}>{plain ? <PlainLink label={shortHref(href)} /> : <ExtLink href={href} />}{part.slice(href.length)}</span>;
    }
    if (part.startsWith("file://") || part.startsWith("~/") || part.startsWith("/") || /^[A-Za-z]:[\\/]/.test(part)) {
      const cleaned = cleanUrl(part);
      if (isLikelyLocalFilePath(cleaned, false)) {
        return <span key={idx}>{plain ? <PlainFile path={cleaned} /> : <LocalFileChip path={cleaned} />}{part.slice(cleaned.length)}</span>;
      }
    }
    return <span key={idx}>{part}</span>;
  });
}
