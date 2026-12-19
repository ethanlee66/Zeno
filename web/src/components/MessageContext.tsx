import { Fragment, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import {
  ChevronDown, ChevronUp,
  Image as ImageIcon, MessageCircle, Paperclip,
} from "lucide-react";
import { ApiError, fetchMessageContext } from "../api";
import { tr, useT } from "../i18n";
import type { ContextMessage, DomainId, MessageContextResponse } from "../types";
import { sourceChannelFromId } from "../utils/cockpit";
import { errMsg } from "../utils/common";
import { SourceIcon } from "./SourceIcon";
import { Button, Skeleton } from "./ui";

export type MessageContextState = { kind: "loading" } | { kind: "ok"; data: MessageContextResponse } | { kind: "error"; message: string };

const cache = new Map<string, MessageContextState>();
const inflight = new Map<string, Promise<MessageContextState>>();

function describeError(err: unknown): string {
  if (err instanceof ApiError) {
    const code = (err.data as { code?: string } | null)?.code;
    if (err.status === 403 || code === "domain_mismatch") return tr().todos.message.notInDomain;
    if (err.status === 404 || code === "not_found") return tr().todos.message.notFoundLocal;
    return err.message || `HTTP ${err.status}`;
  }
  return errMsg(err, tr().todos.message.loadFailed);
}

export function loadMessageContext(domain: DomainId, id: string): Promise<MessageContextState> {
  const k = `${domain}|${id}`;
  const hit = cache.get(k);
  if (hit) return Promise.resolve(hit);
  const running = inflight.get(k);
  if (running) return running;
  const p = fetchMessageContext(domain, id)
    .then((data): MessageContextState => {
      const s: MessageContextState = data.ok && data.message ? { kind: "ok", data } : { kind: "error", message: data.error || tr().todos.message.notFound };
      cache.set(k, s);
      return s;
    })
    .catch((err): MessageContextState => {
      const s: MessageContextState = { kind: "error", message: describeError(err) };
      if (err instanceof ApiError && (err.status === 403 || err.status === 404)) cache.set(k, s);
      return s;
    })
    .finally(() => inflight.delete(k));
  inflight.set(k, p);
  return p;
}

export function useMessageContext(domain: DomainId | null, id: string | null): MessageContextState | null {
  const k = domain && id ? `${domain}|${id}` : "";
  const [state, setState] = useState<{ k: string; s: MessageContextState } | null>(null);
  useEffect(() => {
    if (!domain || !id) return;
    let cancelled = false;
    const key = `${domain}|${id}`, hit = cache.get(key);
    if (hit) { setState({ k: key, s: hit }); return; }
    setState({ k: key, s: { kind: "loading" } });
    void loadMessageContext(domain, id).then((s) => { if (!cancelled) setState({ k: key, s }); });
    return () => { cancelled = true; };
  }, [domain, id]);
  return !k ? null : state?.k === k ? state.s : cache.get(k) ?? { kind: "loading" };
}

export function formatContextTs(ts?: string) {
  if (!ts) return "";
  const m = ts.match(/(\d{4}-)?(\d{2}-\d{2})[T ](\d{2}:\d{2})/);
  return m ? `${m[2]} ${m[3]}` : ts.slice(0, 16).replace("T", " ");
}

const INLINE_TOKEN_RE = /(!\[[^\]]*\]\((?:img_v\d+_[^)\s]+|image_[^)\s]+)\)|<image\b[^>]*\/?>|<file\b[^>]*\/?>|<(?:media|audio)\b[^>]*\/?>|https?:\/\/[^\s<>"'`）)]+)/gi; // i18n-ignore: fullwidth paren delimiter

function extractXmlAttr(tag: string, attr: string): string {
  const m = tag.match(new RegExp(`${attr}\\s*=\\s*"([^"]+)"`, "i"));
  return m ? m[1].trim() : "";
}

function renderRichLineTokens(text: string): ReactNode {
  const tm = tr().todos.message;
  const nodes: ReactNode[] = [];
  let last = 0;
  let k = 0;
  for (const m of text.matchAll(INLINE_TOKEN_RE)) {
    const idx = m.index ?? 0;
    if (idx > last) nodes.push(text.slice(last, idx));
    const tok = m[0];
    if (/^(!\[|<image\b)/i.test(tok)) {
      nodes.push(
        <span key={k++} className="my-0.5 mr-1 inline-flex items-center gap-1 rounded-md border border-border-default/80 bg-subtle px-2 py-0.5 align-middle text-xs font-medium text-stone-600">
          <ImageIcon className="h-3 w-3 shrink-0 text-stone-400" aria-hidden="true" />
          <span>{tm.attachmentImage}</span>
        </span>,
      );
    } else if (/^<(?:file|media|audio)\b/i.test(tok)) {
      const fileName = extractXmlAttr(tok, "name") || tm.attachmentFile;
      nodes.push(
        <span key={k++} className="my-0.5 mr-1 inline-flex max-w-full items-center gap-1 rounded-md border border-border-default/80 bg-subtle px-2 py-0.5 align-middle text-xs font-medium text-stone-600">
          <Paperclip className="h-3 w-3 shrink-0 text-stone-400" aria-hidden="true" />
          <span className="truncate">{fileName}</span>
        </span>,
      );
    } else {
      nodes.push(
        <a
          key={k++}
          href={tok}
          target="_blank"
          rel="noreferrer"
          onClick={(e) => e.stopPropagation()}
          className="break-all underline decoration-stone-300 underline-offset-2 transition hover:text-brand-ink hover:decoration-brand-ink"
        >
          {tok}
        </a>,
      );
    }
    last = idx + tok.length;
  }
  if (last < text.length) nodes.push(text.slice(last));
  return nodes.length === 1 ? nodes[0] : nodes;
}

function renderLines(lines: string[]): ReactNode {
  return lines.map((line, idx) => (
    <Fragment key={idx}>
      {idx > 0 && "\n"}
      {renderRichLineTokens(line)}
    </Fragment>
  ));
}

function renderMessageContent(content: string | undefined): ReactNode {
  if (!content || !content.trim()) return <span className="italic text-stone-400">{tr().todos.message.empty}</span>;
  const blocks: Array<{ kind: "text" | "quote"; lines: string[] }> = [];
  for (const raw of content.split(/\r?\n/)) {
    const isQuote = /^\s*>\s?/.test(raw);
    const kind = isQuote ? "quote" : "text";
    const line = isQuote ? raw.replace(/^\s*>\s?/, "") : raw;
    const prev = blocks[blocks.length - 1];
    if (prev?.kind === kind) prev.lines.push(line);
    else blocks.push({ kind, lines: [line] });
  }
  if (!blocks.some((b) => b.kind === "quote")) {
    return renderLines(blocks[0]?.lines ?? [content]);
  }
  return (
    <div className="space-y-1.5">
      {blocks.map((b, i) => (b.kind === "quote" ? (
        <div key={i} className="whitespace-pre-wrap break-words rounded-lg border-l-2 border-border-strong bg-subtle/90 px-2.5 py-1.5 text-xs leading-relaxed text-stone-500">
          {renderLines(b.lines)}
        </div>
      ) : (
        <div key={i} className="whitespace-pre-wrap break-words">
          {renderLines(b.lines)}
        </div>
      )))}
    </div>
  );
}

function splitMailSender(sender: string): { name: string; addr: string } {
  const m = sender.match(/^(.+?)\s*<([^>]+)>$/);
  return m ? { name: m[1].trim(), addr: m[2].trim() } : { name: sender.trim(), addr: "" };
}

function senderInitial(name: string): string {
  const clean = name.replace(/^[@[\]【】()（）\s]+/, "").trim(); // i18n-ignore: strips CJK brackets around sender display name
  const first = [...clean][0];
  return first ? first.toUpperCase() : "?";
}

export function isSameBubbleSpeaker(prev: ContextMessage | undefined, curr: ContextMessage): boolean {
  if (!prev) return false;
  const prevOut = prev.direction === "out";
  const currOut = curr.direction === "out";
  if (prevOut !== currOut) return false;
  if (currOut) return true;
  return Boolean(prev.sender && curr.sender && prev.sender === curr.sender);
}

export function MailCard({ m, highlight, parentSubject }: { m: ContextMessage; highlight?: boolean; parentSubject?: string }) {
  const tm = useT().todos.message;
  const out = m.direction === "out";
  const { name, addr } = splitMailSender(m.sender || "");
  const showSubject = Boolean(m.chat_name?.trim() && m.chat_name.trim() !== parentSubject?.trim());
  return (
    <div className={`overflow-hidden rounded-xl border transition-colors ${highlight ? "border-brand-border bg-brand-tint/35 shadow-2xs" : "border-border-default/85 bg-white"}`}>
      <div className={`flex flex-wrap items-center justify-between gap-2 border-b px-3.5 py-2 text-xs ${highlight ? "border-brand-border/65 bg-brand-tint/55" : "border-border-subtle bg-subtle/70"}`}>
        <div className="flex min-w-0 items-center gap-1.5">
          {out ? (
            <>
              <span className="font-semibold text-stone-900">{tm.me}</span>
              <span className="rounded-md bg-pill px-2 py-0.5 text-xs font-medium leading-4 text-stone-600">{tm.sent}</span>
            </>
          ) : (
            <>
              <span className="truncate font-semibold text-stone-800">{name || tm.sender}</span>
              {addr && <span className="truncate font-mono text-xs text-stone-400">{addr}</span>}
            </>
          )}
          {highlight && (
            <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-brand-tint px-1.5 py-0.5 text-2xs font-medium leading-none text-brand-ink">
              <span aria-hidden="true" className="h-1 w-1 rounded-full bg-brand" />
              {tm.cited}
            </span>
          )}
        </div>
        <span className="shrink-0 text-xs tabular-nums text-stone-400">{formatContextTs(m.timestamp)}</span>
      </div>
      <div className="space-y-1.5 px-3.5 py-2.5 text-sm leading-relaxed text-stone-800">
        {showSubject && <div className="text-xs font-medium text-stone-500">{tm.subject(m.chat_name ?? "")}</div>}
        <div className="whitespace-pre-wrap break-words">{renderMessageContent(m.content)}</div>
      </div>
    </div>
  );
}

export function Bubble({ m, highlight, compact = false }: { m: ContextMessage; highlight?: boolean; compact?: boolean }) {
  const tm = useT().todos.message;
  const out = m.direction === "out";
  const showMeta = !compact || Boolean(highlight);
  const senderLabel = m.sender?.trim() || tm.other;

  const citedBadge = highlight ? (
    <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-brand-tint px-1.5 py-0.5 text-2xs font-medium leading-none text-brand-ink">
      <span aria-hidden="true" className="h-1 w-1 rounded-full bg-brand" />
      {tm.cited}
    </span>
  ) : null;

  if (out) {
    return (
      <div className="flex justify-end">
        <div className="flex max-w-[84%] min-w-0 flex-col items-end gap-1">
          {showMeta && (
            <div className="flex flex-wrap items-center justify-end gap-1.5 pr-0.5 text-xs text-stone-400">
              {citedBadge}
              <span className="tabular-nums">{formatContextTs(m.timestamp)}</span>
              <span className="font-medium text-stone-600">{tm.me}</span>
            </div>
          )}
          <div
            className={`whitespace-pre-wrap break-words rounded-2xl rounded-tr-sm border px-3.5 py-2 text-left text-sm leading-[1.62] ${
              highlight
                ? "border-brand-border bg-brand-tint/75 text-stone-900 shadow-2xs"
                : "border-border-default/90 bg-pill text-stone-900"
            }`}
          >
            {renderMessageContent(m.content)}
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="flex items-start gap-2">
      {showMeta ? (
        <span
          aria-hidden="true"
          className="mt-0.5 flex h-6 w-6 shrink-0 items-center justify-center rounded-full border border-border-default/80 bg-white text-2xs font-semibold text-stone-600 shadow-2xs"
        >
          {senderInitial(senderLabel)}
        </span>
      ) : (
        <span aria-hidden="true" className="w-6 shrink-0" />
      )}
      <div className="flex max-w-[84%] min-w-0 flex-col items-start gap-1">
        {showMeta && (
          <div className="flex flex-wrap items-center gap-1.5 pl-0.5 text-xs text-stone-400">
            <span className="max-w-[13rem] truncate font-medium text-stone-600">{senderLabel}</span>
            <span className="tabular-nums">{formatContextTs(m.timestamp)}</span>
            {citedBadge}
          </div>
        )}
        <div
          className={`whitespace-pre-wrap break-words rounded-2xl rounded-tl-sm border px-3.5 py-2 text-left text-sm leading-[1.62] ${
            highlight
              ? "border-brand-border bg-brand-tint/65 text-stone-900 shadow-2xs"
              : "border-border-default/85 bg-white text-stone-800 shadow-2xs"
          }`}
        >
          {renderMessageContent(m.content)}
        </div>
      </div>
    </div>
  );
}

export function MessageContext({ domain, id, before = 1, after = 1 }: {
  domain: DomainId; id: string; before?: number; after?: number;
}) {
  const tm = useT().todos.message;
  const state = useMessageContext(domain, id);
  const [expanded, setExpanded] = useState(false);
  const scrollBoxRef = useRef<HTMLDivElement | null>(null);
  const targetItemRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => { setExpanded(false); }, [domain, id]);

  const okData = state?.kind === "ok" ? state.data : null;
  const totalContext = okData ? okData.before.length + okData.after.length : 0;
  const shownBefore = okData ? (expanded ? okData.before : before > 0 ? okData.before.slice(-before) : []) : [];
  const shownAfter = okData ? (expanded ? okData.after : after > 0 ? okData.after.slice(0, after) : []) : [];
  const hidden = okData ? okData.before.length - shownBefore.length + (okData.after.length - shownAfter.length) : 0;

  const rawContent = okData?.message.content ?? "";
  const isLongSingle = rawContent.length > 160 || rawContent.split(/\r?\n/).length > 3;
  const isCompactCollapsed = !expanded && before === 0 && after === 0;
  const canToggleExpand = totalContext > 0 || isLongSingle;

  useLayoutEffect(() => {
    if (!expanded || state?.kind !== "ok") return;
    const box = scrollBoxRef.current;
    const target = targetItemRef.current;
    if (!box || !target) return;
    const top = target.offsetTop - box.offsetTop - (box.clientHeight - target.offsetHeight) / 2;
    box.scrollTop = Math.max(0, top);
  }, [expanded, state?.kind, id]);

  const isMail = id.startsWith("mail:");
  const sourceChannel = sourceChannelFromId(id);
  const chatName = okData?.message.chat_name?.trim() || "";
  const msgSender = okData ? (okData.message.direction === "out" ? tm.me : okData.message.sender || tm.other) : "";
  const msgTs = okData ? formatContextTs(okData.message.timestamp) : "";

  const toggleLabel = expanded
    ? (totalContext > 0 ? tm.collapse(isMail) : tm.collapseBody)
    : (hidden > 0 ? tm.expand(isMail, hidden) : tm.expandBody);

  const threadItems: Array<{ m: ContextMessage; highlight: boolean }> = okData
    ? [
        ...shownBefore.map((m) => ({ m, highlight: false })),
        { m: okData.message, highlight: true },
        ...shownAfter.map((m) => ({ m, highlight: false })),
      ]
    : [];

  return (
    <div className="overflow-hidden rounded-xl border border-border-default bg-white shadow-2xs">
      <div className="flex items-center gap-2 border-b border-border-subtle bg-subtle px-3.5 py-2 text-xs text-stone-400">
        <div className="flex min-w-0 items-center gap-1.5">
          {sourceChannel ? <SourceIcon source={sourceChannel} size={14} /> : <MessageCircle className="h-3.5 w-3.5 shrink-0 text-stone-400" />}
          <span className="min-w-0 truncate font-medium text-stone-700">{chatName || (isMail ? tm.mailExcerpt : tm.excerpt)}</span>
          {isCompactCollapsed && msgSender && msgSender !== chatName && (
            <>
              <span className="text-stone-300">·</span>
              <span className="max-w-[14rem] shrink-0 truncate text-stone-500">{isMail ? splitMailSender(msgSender).name || msgSender : msgSender}</span>
            </>
          )}
          {isCompactCollapsed && msgTs && (
            <>
              <span className="text-stone-300">·</span>
              <span className="shrink-0 text-xs tabular-nums text-stone-400">{msgTs}</span>
            </>
          )}
        </div>
        <div className="ml-auto flex shrink-0 items-center gap-1">
          {okData && canToggleExpand && (
            <Button
              variant="ghost"
              size="icon-xs"
              aria-expanded={expanded}
              aria-label={toggleLabel}
              onClick={() => setExpanded((v) => !v)}
              className="text-stone-500 hover:text-stone-900"
            >
              {expanded ? <ChevronUp className="h-3.5 w-3.5" aria-hidden="true" /> : <ChevronDown className="h-3.5 w-3.5" aria-hidden="true" />}
            </Button>
          )}
        </div>
      </div>

      {!state || state.kind === "loading" ? (
        <div className="space-y-2 px-3.5 py-3"><Skeleton className="h-3.5 w-2/3" /><Skeleton className="h-4 w-full" /></div>
      ) : state.kind === "error" ? (
        <div className="px-3.5 py-3 text-xs text-stone-400">{state.message}</div>
      ) : isCompactCollapsed ? (
        <div className="zeno-detail-enter relative px-3.5 py-2.5">
          <div className={`whitespace-pre-wrap break-words text-sm leading-[1.65] text-stone-800 ${isLongSingle ? "max-h-28 overflow-hidden" : ""}`}>
            {renderMessageContent(state.data.message.content)}
          </div>
          {isLongSingle && (
            <div aria-hidden="true" className="pointer-events-none absolute inset-x-3.5 bottom-2.5 h-8 bg-gradient-to-t from-white via-white/85 to-transparent" />
          )}
        </div>
      ) : (
        <div
          key={id}
          ref={scrollBoxRef}
          className="zeno-detail-enter relative max-h-[340px] overflow-y-auto overscroll-contain bg-subtle/45 px-3.5 py-3.5"
        >
          {isMail ? (
            <div className="space-y-2.5">
              {threadItems.map(({ m, highlight }) => (
                <div key={m.id} ref={highlight ? targetItemRef : undefined}>
                  <MailCard m={m} highlight={highlight} parentSubject={state.data.message.chat_name} />
                </div>
              ))}
            </div>
          ) : (
            <div>
              {threadItems.map(({ m, highlight }, idx) => {
                const compact = idx > 0 && !highlight && !threadItems[idx - 1].highlight && isSameBubbleSpeaker(threadItems[idx - 1].m, m);
                return (
                  <div
                    key={m.id}
                    ref={highlight ? targetItemRef : undefined}
                    className={idx === 0 ? "" : compact ? "mt-1.5" : "mt-3"}
                  >
                    <Bubble m={m} highlight={highlight} compact={compact} />
                  </div>
                );
              })}
            </div>
          )}
          {!expanded && hidden > 0 && (
            <div className="mt-2.5 border-t border-border-subtle pt-2 pl-1">
              <button type="button" onClick={() => setExpanded(true)} className="text-xs font-medium text-stone-500 transition hover:text-stone-900">
                {tm.expandMore(isMail, hidden)}
              </button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
