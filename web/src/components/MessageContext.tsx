import { useEffect, useState, type ReactNode } from "react";
import { ChevronLeft, ChevronRight, ExternalLink, Mail, MessageCircle } from "lucide-react";
import { ApiError, fetchMessageContext } from "../api";
import { tr, useT } from "../i18n";
import type { ContextMessage, DomainId, MessageContextResponse } from "../types";
import { errMsg, useCopyFeedback } from "../utils/common";
import { Button, Collapsible, CopyIcon, Skeleton, Tooltip } from "./ui";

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

function renderMessageContent(content: string | undefined, dark = false): ReactNode {
  if (!content) return <span className="italic text-stone-400">{tr().todos.message.empty}</span>;
  const blocks: Array<{ kind: "text" | "quote"; lines: string[] }> = [];
  for (const raw of content.split(/\r?\n/)) {
    const isQuote = /^\s*>\s?/.test(raw), kind = isQuote ? "quote" : "text", line = isQuote ? raw.replace(/^\s*>\s?/, "") : raw;
    const prev = blocks[blocks.length - 1];
    if (prev?.kind === kind) prev.lines.push(line); else blocks.push({ kind, lines: [line] });
  }
  if (!blocks.some((b) => b.kind === "quote")) return content;
  return (
    <div className="space-y-2">
      {blocks.map((b, i) => b.kind === "quote"
        ? <div key={i} className={`rounded-lg border-l-2 px-2.5 py-1.5 text-xs leading-relaxed ${dark ? "border-white/30 bg-white/10 text-stone-300" : "border-stone-300/90 bg-stone-100/80 text-stone-500"}`}>{b.lines.join("\n")}</div>
        : <div key={i} className="whitespace-pre-wrap break-words">{b.lines.join("\n")}</div>)}
    </div>
  );
}

function splitMailSender(sender: string): { name: string; addr: string } {
  const m = sender.match(/^(.+?)\s*<([^>]+)>$/);
  return m ? { name: m[1].trim(), addr: m[2].trim() } : { name: sender.trim(), addr: "" };
}

export function MailCard({ m, highlight, parentSubject }: { m: ContextMessage; highlight?: boolean; parentSubject?: string }) {
  const tm = useT().todos.message;
  const out = m.direction === "out";
  const { name, addr } = splitMailSender(m.sender || "");
  const showSubject = Boolean(m.chat_name?.trim() && m.chat_name.trim() !== parentSubject?.trim());
  return (
    <div className={`overflow-hidden rounded-xl border transition-colors ${highlight ? "border-amber-300/90 bg-amber-50/55 ring-1 ring-amber-200/80" : "border-stone-200/85 bg-white"}`}>
      <div className={`flex flex-wrap items-baseline justify-between gap-2 border-b px-3.5 py-2 text-xs ${highlight ? "border-amber-200/70 bg-amber-50/70" : "border-stone-100 bg-stone-50/55"}`}>
        <div className="flex min-w-0 items-baseline gap-1.5">
          {out ? (
            <>
              <span className="font-semibold text-stone-900">{tm.me}</span>
              <span className="rounded-md bg-stone-200/80 px-2 py-0.5 text-xs font-medium leading-4 text-stone-600">{tm.sent}</span>
            </>
          ) : (
            <>
              <span className="truncate font-semibold text-stone-800">{name || tm.sender}</span>
              {addr && <span className="truncate font-mono text-2xs text-stone-400">{addr}</span>}
            </>
          )}
        </div>
        <span className="shrink-0 font-mono text-2xs tabular-nums text-stone-400">{formatContextTs(m.timestamp)}</span>
      </div>
      <div className="space-y-1.5 px-3.5 py-2.5 text-sm leading-relaxed text-stone-800">
        {showSubject && <div className="text-xs font-medium text-stone-500">{tm.subject(m.chat_name ?? "")}</div>}
        <div className="whitespace-pre-wrap break-words">{renderMessageContent(m.content)}</div>
      </div>
    </div>
  );
}

export function Bubble({ m, highlight }: { m: ContextMessage; highlight?: boolean }) {
  const tm = useT().todos.message;
  const out = m.direction === "out";
  return (
    <div className={`flex ${out ? "justify-end" : "justify-start"}`}>
      <div className={`flex max-w-[85%] flex-col gap-1 ${out ? "items-end text-right" : "items-start"}`}>
        <div className="flex items-center gap-1.5 text-xs text-stone-400">
          {!out && <span className="font-medium text-stone-500">{m.sender || tm.other}</span>}
          <span className="font-mono">{formatContextTs(m.timestamp)}</span>
          {out && <span className="font-medium text-stone-500">{tm.me}</span>}
        </div>
        <div className={`whitespace-pre-wrap break-words rounded-2xl px-3.5 py-2 text-left text-sm leading-relaxed ${highlight ? "bg-amber-50/90 text-stone-900 ring-1 ring-amber-300/90" : out ? "bg-stone-900 text-white" : "bg-stone-100 text-stone-800"}`}>
          {renderMessageContent(m.content, out && !highlight)}
        </div>
      </div>
    </div>
  );
}

function CompactLine({ m, highlight }: { m: ContextMessage; highlight?: boolean }) {
  const out = m.direction === "out";
  const tm = useT().todos.message;
  const isMail = m.id.startsWith("mail:");
  const sender = out ? tm.me : (isMail ? splitMailSender(m.sender || "").name : m.sender) || tm.other;
  return (
    <div className={highlight ? "rounded-lg border-l-2 border-amber-400 bg-amber-50/60 py-2 pr-3 pl-3" : "px-3 py-1.5"}>
      <div className="flex items-baseline gap-2 text-xs text-stone-400">
        <span className={`font-medium ${out ? "text-stone-900" : "text-stone-600"}`}>{sender}</span>
        <span className="font-mono text-xs">{formatContextTs(m.timestamp)}</span>
      </div>
      <div className={`mt-1 whitespace-pre-wrap break-words text-sm leading-relaxed ${highlight ? "text-stone-900" : "line-clamp-2 text-stone-600"}`}>{renderMessageContent(m.content)}</div>
    </div>
  );
}

export function MessageContext({ domain, id, before = 1, after = 1, sourceIndex = 0, sourceTotal = 1, onSelectSource, onOpenFull }: {
  domain: DomainId; id: string; before?: number; after?: number; sourceIndex?: number; sourceTotal?: number; onSelectSource?: (idx: number) => void; onOpenFull?: () => void;
}) {
  const tm = useT().todos.message;
  const state = useMessageContext(domain, id);
  const [expanded, setExpanded] = useState(false);
  const { copied, copy } = useCopyFeedback();
  useEffect(() => { setExpanded(false); }, [domain, id]);

  const okData = state?.kind === "ok" ? state.data : null;
  const shownBefore = okData ? (expanded ? okData.before : before > 0 ? okData.before.slice(-before) : []) : [];
  const shownAfter = okData ? (expanded ? okData.after : after > 0 ? okData.after.slice(0, after) : []) : [];
  const hidden = okData ? okData.before.length - shownBefore.length + (okData.after.length - shownAfter.length) : 0;
  const isCompactCollapsed = !expanded && before === 0 && after === 0;
  const isMail = id.startsWith("mail:");
  const chatName = okData?.message.chat_name?.trim() || "";
  const msgSender = okData ? (okData.message.direction === "out" ? tm.me : okData.message.sender || tm.other) : "";
  const msgTs = okData ? formatContextTs(okData.message.timestamp) : "";

  return (
    <div className="group/quote overflow-hidden rounded-xl border border-stone-200/85 bg-white shadow-[0_1px_2px_rgba(28,25,23,0.03)]">
      <div className="flex items-center gap-2 border-b border-stone-100 bg-[#faf9f6] px-3.5 py-2 text-xs text-stone-400">
        <div className="flex min-w-0 items-center gap-1.5">
          {isMail ? <Mail className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-label={tm.mail} /> : <MessageCircle className="h-3.5 w-3.5 shrink-0 text-stone-400" />}
          <span className="min-w-0 truncate font-medium text-stone-700">{chatName || (isMail ? tm.mailExcerpt : tm.excerpt)}</span>
          {isCompactCollapsed && msgSender && msgSender !== chatName && (<><span className="text-stone-300">·</span><span className="shrink-0 truncate max-w-[14rem] text-stone-500">{isMail ? splitMailSender(msgSender).name || msgSender : msgSender}</span></>)}
          {isCompactCollapsed && msgTs && (<><span className="text-stone-300">·</span><span className="shrink-0 font-mono text-xs tabular-nums text-stone-400">{msgTs}</span></>)}
        </div>
        <div className="ml-auto flex shrink-0 items-center gap-1.5">
          {isCompactCollapsed && hidden > 0 && (
            <button type="button" onClick={() => setExpanded(true)} className="rounded-md border border-stone-200/80 bg-white px-2 py-0.5 text-xs font-medium text-stone-600 transition hover:border-stone-300 hover:text-stone-900">
              {tm.expand(isMail, hidden)}
            </button>
          )}
          {sourceTotal > 1 && onSelectSource && (
            <div className="inline-flex items-center rounded-md border border-stone-200/80 bg-white px-0.5 text-xs tabular-nums text-stone-500">
              <button type="button" disabled={sourceIndex <= 0} onClick={() => onSelectSource(sourceIndex - 1)} aria-label={tm.prevSource} className="p-0.5 transition hover:text-stone-900 disabled:opacity-35"><ChevronLeft className="h-3 w-3" /></button>
              <span className="px-1">{sourceIndex + 1}/{sourceTotal}</span>
              <button type="button" disabled={sourceIndex >= sourceTotal - 1} onClick={() => onSelectSource(sourceIndex + 1)} aria-label={tm.nextSource} className="p-0.5 transition hover:text-stone-900 disabled:opacity-35"><ChevronRight className="h-3 w-3" /></button>
            </div>
          )}
          <Tooltip content={copied ? tm.copiedId(id) : tm.copyIdTip(isMail, id)}>
            <Button variant="ghost" size="icon-xs" onClick={() => copy(id)} aria-label={tm.copyIdAria(isMail)} className="text-stone-400 opacity-0 transition-opacity group-hover/quote:opacity-100 focus-visible:opacity-100">
              <CopyIcon copied={copied} className="h-3 w-3" />
            </Button>
          </Tooltip>
          {onOpenFull && (
            <Tooltip content={tm.openFullTip(isMail)}>
              <Button variant="ghost" size="icon-xs" onClick={onOpenFull} aria-label={tm.openFullAria(isMail)} className="text-stone-400 hover:text-stone-700"><ExternalLink className="h-3 w-3" /></Button>
            </Tooltip>
          )}
        </div>
      </div>
      {!state || state.kind === "loading" ? (
        <div className="space-y-2 px-3.5 py-3"><Skeleton className="h-3.5 w-2/3" /><Skeleton className="h-4 w-full" /></div>
      ) : state.kind === "error" ? (
        <div className="px-3.5 py-3 text-xs text-stone-400">{state.message}</div>
      ) : (
        <div key={id} className="zeno-detail-enter px-2 py-2">
          <Collapsible open={!isCompactCollapsed && shownBefore.length > 0}>
            <div className="space-y-1 pb-1">{shownBefore.map((m) => <CompactLine key={m.id} m={m} />)}</div>
          </Collapsible>
          {isCompactCollapsed ? (
            <div className="px-2 py-1 text-sm leading-[1.65] text-stone-900">{renderMessageContent(state.data.message.content)}</div>
          ) : (
            <CompactLine m={state.data.message} highlight />
          )}
          <Collapsible open={!isCompactCollapsed && shownAfter.length > 0}>
            <div className="space-y-1 pt-1">{shownAfter.map((m) => <CompactLine key={m.id} m={m} />)}</div>
          </Collapsible>
          {!isCompactCollapsed && (hidden > 0 || expanded) && (
            <div className="mt-1.5 border-t border-stone-100 pt-1.5 pl-2">
              <button type="button" onClick={() => setExpanded((v) => !v)} className="text-xs font-medium text-stone-500 transition hover:text-stone-900">
                {expanded ? tm.collapse(isMail) : tm.expandMore(isMail, hidden)}
              </button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
