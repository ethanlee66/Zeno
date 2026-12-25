import { useCallback, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { Code, Eye, Maximize2, RotateCcw, X } from "lucide-react";
import { useT } from "../../i18n";
import { unwrapToolCall } from "../../legacy";
import type { ChatToolRecord, HtmlViewPage, HtmlViewQuery } from "../../types";
import { cn } from "../../utils/cn";
import { CodePreviewView } from "../file-preview/FilePreviewRenderers";
import { Button, Dialog, DialogContent, DialogTitle, Skeleton, Tooltip, useConfirm } from "../ui";
import {
  buildHtmlViewDocument, HTML_VIEW_SANDBOX, parseHtmlViewMessage, readableSource, themeCss, type HtmlViewMessage, type HtmlViewScheme,
} from "./htmlViewDocument";
import { useHtmlView } from "./htmlViewStore";

function subscribeTheme(notify: () => void): () => void {
  const observer = new MutationObserver(notify);
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-accent"] });
  return () => observer.disconnect();
}

function readScheme(): HtmlViewScheme {
  return document.documentElement.dataset.theme === "dark" ? "dark" : "light";
}

function readThemeCss(): string {
  const style = getComputedStyle(document.documentElement);
  return themeCss(readScheme(), (name) => style.getPropertyValue(name));
}

/** A page may only act on the owner's own click or key press in it: that focuses the frame and activates this window. */
function ownerActedIn(frame: HTMLIFrameElement): boolean {
  return document.activeElement === frame && (navigator.userActivation?.isActive ?? true);
}

interface HtmlFrameProps {
  page: HtmlViewPage;
  className?: string;
  /** Set when the frame fits its content. */
  height?: number;
  onMessage: (message: HtmlViewMessage) => void;
}

function HtmlFrame({ page, className, height, onMessage }: HtmlFrameProps) {
  const css = useSyncExternalStore(subscribeTheme, readThemeCss);
  const screenHeight = height === undefined ? undefined : page.height;
  const srcDoc = useMemo(() => buildHtmlViewDocument(page.html, css, screenHeight), [page.html, css, screenHeight]);
  const onMessageRef = useRef(onMessage);
  onMessageRef.current = onMessage;
  const listen = useCallback((frame: HTMLIFrameElement | null) => {
    if (!frame) return;
    const receive = (event: MessageEvent) => {
      if (event.source !== frame.contentWindow) return;
      const message = parseHtmlViewMessage(event.data);
      if (message && (message.type === "height" || ownerActedIn(frame))) onMessageRef.current(message);
    };
    window.addEventListener("message", receive);
    return () => window.removeEventListener("message", receive);
  }, []);
  return (
    <iframe
      ref={listen}
      title={page.title}
      srcDoc={srcDoc}
      sandbox={HTML_VIEW_SANDBOX}
      referrerPolicy="no-referrer"
      className={cn("block w-full border-0 bg-transparent", className)}
      style={{ height, colorScheme: readScheme() }}
    />
  );
}

interface HtmlViewProps {
  query: HtmlViewQuery;
  /** Puts the picked answer into the message box; the owner sends it. */
  onReply?: (text: string) => void;
}

function HtmlView({ query, onReply }: HtmlViewProps) {
  const tt = useT();
  const t = tt.ask.htmlView;
  const { state, retry } = useHtmlView(query);
  const { confirm, dialog: confirmDialog } = useConfirm();
  const [contentHeight, setContentHeight] = useState<number | null>(null);
  const [showSource, setShowSource] = useState(false);
  const [expanded, setExpanded] = useState(false);

  if (state.kind === "loading") return <Skeleton className="h-40 w-full" />;
  if (state.kind === "failed") {
    return (
      <div className="flex items-center gap-2 text-xs text-ink-3">
        <span>{t.failed(query.title)}</span>
        <Button variant="ghost" size="xs" onClick={retry}><RotateCcw className="h-3 w-3" aria-hidden="true" />{tt.common.retry}</Button>
      </div>
    );
  }

  const { page } = state;
  const handle = (message: HtmlViewMessage, inline: boolean) => {
    if (message.type === "height") {
      if (inline) setContentHeight(message.height);
      return;
    }
    if (message.type === "reply") {
      setExpanded(false);
      onReply?.(message.text);
      return;
    }
    void confirm({ title: t.openLink, description: message.url, confirmText: t.open }).then((ok) => {
      if (ok) window.open(message.url, "_blank", "noopener,noreferrer");
    });
  };

  return (
    <section className="group/view min-w-0">
      <header className="flex items-center gap-1 text-xs text-ink-3">
        <span className="min-w-0 flex-1 truncate" title={page.title}>{page.title}</span>
        <Tooltip content={showSource ? t.showPage : t.showSource}>
          <Button variant="ghost" size="xs" onClick={() => setShowSource((v) => !v)} aria-label={showSource ? t.showPage : t.showSource}>
            {showSource ? <Eye className="h-3.5 w-3.5" aria-hidden="true" /> : <Code className="h-3.5 w-3.5" aria-hidden="true" />}
          </Button>
        </Tooltip>
        <Tooltip content={t.expand}>
          <Button variant="ghost" size="xs" onClick={() => setExpanded(true)} aria-label={t.expand}><Maximize2 className="h-3.5 w-3.5" aria-hidden="true" /></Button>
        </Tooltip>
      </header>
      {showSource
        ? <div className="mt-1 h-96 overflow-hidden rounded-lg border border-line"><CodePreviewView text={readableSource(page.html)} /></div>
        : <HtmlFrame page={page} height={contentHeight ?? page.height} onMessage={(m) => handle(m, true)} />}
      <Dialog open={expanded} onOpenChange={setExpanded}>
        <DialogContent className="flex h-[92dvh] max-w-[1400px] flex-col bg-shell">
          <div className="flex shrink-0 items-center gap-2 border-b border-line py-2 pr-2 pl-4">
            <DialogTitle className="min-w-0 flex-1 truncate text-base font-semibold text-ink-primary">{page.title}</DialogTitle>
            <Button variant="ghost" size="sm" onClick={() => setExpanded(false)} aria-label={tt.common.close}><X className="h-4 w-4" aria-hidden="true" /></Button>
          </div>
          <HtmlFrame page={page} className="min-h-0 flex-1" onMessage={(m) => handle(m, false)} />
        </DialogContent>
      </Dialog>
      {confirmDialog}
    </section>
  );
}

export interface HtmlViewsProps {
  toolCalls?: ChatToolRecord[];
  sessionId?: string;
  onReply?: (text: string) => void;
}

/** The pages an agent showed during one reply (`zeno_show_html`), in order. */
export function HtmlViews({ toolCalls, sessionId, onReply }: HtmlViewsProps) {
  if (!sessionId) return null;
  const queries = (toolCalls ?? []).flatMap((call) => {
    // Some engines report a refused call as complete.
    if (call.status !== "complete" || /^\{"ok":\s*false/.test(call.summary ?? "")) return [];
    const { bare, args } = unwrapToolCall(call.name, call.arguments);
    if (bare !== "show_html" || typeof args.title !== "string") return [];
    return [{ id: call.id, query: { session: sessionId, title: args.title, at: call.at, duration_ms: call.duration_ms } }];
  });
  if (queries.length === 0) return null;
  return (
    <div className="space-y-4">
      {queries.map(({ id, query }) => <HtmlView key={id} query={query} onReply={onReply} />)}
    </div>
  );
}
