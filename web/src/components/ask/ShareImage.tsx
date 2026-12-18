import { CircleAlert } from "lucide-react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { tr } from "../../i18n";
import { MarkdownBody } from "../MarkdownBody";
import { imageAttachments } from "./chatAttachments";
import { chosenOptionId, extractChoice, type ChoiceSpec } from "./choice";
import { ChoiceCard, type ChoiceState } from "./ChoiceCard";
import { ShareDraftCard, ShareProposalCard, ShareReplyBody, ShareSubagentGroup, ShareTaskGroupCard } from "./ShareCards";
import type { AskMessage } from "./useAskZeno";

// Everything here stays local: the image is rendered in-page and only ever goes to the clipboard or a download.

export const eventKindLabel = (kind?: string) => (kind && tr().ask.share.eventKinds[kind]) || tr().ask.share.systemEvent;

/** Messages that can be picked for sharing (finished turns only). */
export const isShareable = (m: AskMessage) => m.status !== "running";

const SHARE_WIDTH = 800;
const getShareBg = () => (typeof window !== "undefined" ? getComputedStyle(document.documentElement).getPropertyValue("--surface-shell").trim() : "") || "var(--surface-shell)";
const MAX_PIXELS_TALL = 16000;

function ShareMessage({ m, domainShort, replyText }: { m: AskMessage; domainShort: (id: string) => string | undefined; replyText?: string }) {
  if (m.role === "user") {
    const images = imageAttachments(m.attachments), files = (m.attachments ?? []).filter((a) => a.kind === "file");
    // Attachment URLs are same-origin (or local blob: previews), so modern-screenshot can inline them.
    return (
      <div className="flex flex-col items-end gap-2">
        {images.length > 0 && (
          <div className="flex max-w-[82%] flex-wrap justify-end gap-2">
            {images.map((a, i) => (
              // A swept image hides itself synchronously on error, revealing the placeholder text underneath before export.
              <div key={a.id ?? `${a.url}-${i}`} className="relative flex size-[120px] items-center justify-center rounded-xl border border-dashed border-stone-300 bg-stone-50 text-xs text-stone-400">
                {tr().ask.image.expired}
                <img src={a.url} alt={a.name} width={120} height={120} onError={(e) => { e.currentTarget.style.display = "none"; }} className="absolute inset-0 size-full rounded-xl border border-stone-200/80 bg-white object-cover" />
              </div>
            ))}
          </div>
        )}
        {files.length > 0 && (
          <div className="flex max-w-[82%] flex-wrap justify-end gap-2">
            {files.map((a, i) => (
              <div key={a.id ?? `${a.url}-${i}`} className="max-w-[240px] truncate rounded-xl border border-stone-200/80 bg-white px-3 py-2 text-xs text-stone-600">
                <span className="text-stone-400">{tr().ask.share.filePrefix}</span>{a.name}
              </div>
            ))}
          </div>
        )}
        {m.content && (
          <div className="max-w-[82%] whitespace-pre-wrap break-words rounded-[18px] rounded-br-[4px] border border-stone-200/80 bg-white px-4 py-2.5 text-sm leading-[1.7] text-stone-900 shadow-[0_1px_2px_rgb(28_25_23_/_0.04)]">
            {m.content}
          </div>
        )}
      </div>
    );
  }
  if (m.role === "subagent_report") {
    const t = tr().ask.subagents;
    const isCard = m.runId?.startsWith("card:");
    const heading = isCard ? t.reportCardDone : eventKindLabel("subagents_done");
    return (
      <div className="space-y-2 rounded-xl border border-border-default bg-subtle px-4 py-3">
        <div className="flex items-center gap-2 text-xs text-stone-500">
          <span className="rounded-md bg-stone-100 px-2 py-0.5 text-xs font-medium leading-4 text-stone-600">{heading}</span>
        </div>
        {(m.spawns ?? []).length > 0 && (
          <div className="space-y-0.5 text-sm leading-relaxed text-stone-700">
            {(m.spawns ?? []).map((sp) => (
              <div key={sp.proposal_id}>{sp.title}<span className="text-stone-400">{` · ${domainShort(sp.domain) ?? sp.domain} · ${sp.state ? t.state[sp.state] : t.reportPending}`}</span></div>
            ))}
          </div>
        )}
        {m.content.trim() && (
          <pre className="whitespace-pre-wrap break-words rounded-lg bg-white/80 px-3 py-2 font-sans text-xs leading-relaxed text-stone-600">{m.content.trim()}</pre>
        )}
      </div>
    );
  }
  if (m.role === "system_event" && m.eventKind === "session_proposal" && (m.proposals ?? []).length > 0) {
    return (
      <div className="space-y-2.5">
        {(m.proposals ?? []).map((p) => <ShareProposalCard key={p.id} proposal={p} domainShort={domainShort} />)}
      </div>
    );
  }
  if (m.role === "system_event") {
    const dom = m.eventDomain ? domainShort(m.eventDomain) : undefined;
    return (
      <div className="space-y-2.5 rounded-xl border border-border-default bg-subtle px-4 py-3">
        <div className="flex items-center gap-2 text-xs text-stone-500">
          <span className="rounded-md bg-stone-100 px-2 py-0.5 text-xs font-medium leading-4 text-stone-600">{eventKindLabel(m.eventKind)}</span>
          {dom && <span className="font-medium text-stone-600">{dom}</span>}
        </div>
        {m.content.trim() && <MarkdownBody markdown={m.content} plain className="leading-[1.7] text-stone-700" />}
        {(m.proposals ?? []).length > 0 && (
          <div className="space-y-2 pt-0.5">
            {(m.proposals ?? []).map((p) => <ShareProposalCard key={p.id} proposal={p} domainShort={domainShort} />)}
          </div>
        )}
      </div>
    );
  }
  const { body, choice } = extractChoice(m.content, false);
  const showError = Boolean(m.errorText && (m.status === "error" || !body.trim()));
  return (
    <div className="min-w-0 space-y-2.5">
      {!!m.spawns?.length && <ShareSubagentGroup spawns={m.spawns} domainShort={domainShort} />}
      {(body.trim() || m.steers?.some((s) => s.status === "delivered")) && <ShareReplyBody body={body} steers={m.steers} />}
      {choice && <ChoiceCard choice={choice} state={choiceStateOf(choice, replyText)} clickable={false} onPick={() => {}} />}
      {!!m.proposals?.length && (
        <div className="space-y-2.5">
          {m.proposals.map((p) => <ShareProposalCard key={p.id} proposal={p} domainShort={domainShort} />)}
        </div>
      )}
      {!!m.taskGroups?.length && (
        <div className="space-y-2.5">
          {m.taskGroups.map((v) => <ShareTaskGroupCard key={v.group.id} view={v} domainShort={domainShort} />)}
        </div>
      )}
      {!!m.drafts?.length && (
        <div className="space-y-2">
          {m.drafts.map((d) => <ShareDraftCard key={d.id} draft={d} domainShort={domainShort} />)}
        </div>
      )}
      {showError && (
        <div className="flex items-start gap-2 rounded-xl border border-rose-200 bg-rose-50 px-3.5 py-2.5 text-xs leading-relaxed text-rose-700">
          <CircleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span className="min-w-0 flex-1 break-words">{m.errorText}</span>
        </div>
      )}
    </div>
  );
}

/** Same rule as the live thread: the first user message after a choice decides what was picked. */
function choiceStateOf(choice: ChoiceSpec, replyText?: string): ChoiceState {
  if (replyText === undefined) return { kind: "open" };
  const id = chosenOptionId(replyText, choice);
  return id ? { kind: "chosen", id } : { kind: "replied" };
}

/** `messages` must already be in thread (chronological) order. */
export interface ShareCanvasProps {
  messages: AskMessage[]; domainShort: (id: string) => string | undefined;
  /** Assistant message id → content of the first user message after it (from the full thread, not just the selection). */
  replies?: ReadonlyMap<string, string>;
}

/** Fixed-width, light, non-interactive export layout (not a screenshot of the live thread). */
export function ShareCanvas({ messages, domainShort, replies }: ShareCanvasProps) {
  return (
    <div style={{ width: SHARE_WIDTH }} className="bg-shell px-9 py-10 text-stone-800 antialiased">
      <div className="space-y-7">
        {messages.map((m) => <ShareMessage key={m.id} m={m} domainShort={domainShort} replyText={replies?.get(m.id)} />)}
      </div>
      <footer className="mt-14 flex items-center justify-center gap-2.5">
        <img src="/favicon.svg" alt="" width={40} height={40} className="size-10 rounded-[10px]" />
        <span className="text-xl font-bold tracking-tight text-stone-900">Zeno</span>
      </footer>
    </div>
  );
}

export class ShareTooLongError extends Error {
  constructor() { super(tr().ask.share.tooLong); this.name = "ShareTooLongError"; }
}

const waitForImages = (root: HTMLElement) => Promise.all(Array.from(root.querySelectorAll("img")).map((img) =>
  img.complete ? img.decode().catch(() => undefined) : new Promise<void>((resolve) => { img.onload = img.onerror = () => resolve(); })));

/** Mounts ShareCanvas offscreen, waits for fonts/images, and rasterizes it to a PNG. */
export async function renderShareImage(messages: AskMessage[], domainShort: ShareCanvasProps["domainShort"], replies?: ShareCanvasProps["replies"]): Promise<Blob> {
  const host = document.createElement("div");
  host.setAttribute("aria-hidden", "true");
  Object.assign(host.style, { position: "fixed", left: "-100000px", top: "0", width: `${SHARE_WIDTH}px`, pointerEvents: "none" });
  document.body.appendChild(host);
  const root = createRoot(host);
  try {
    flushSync(() => root.render(<ShareCanvas messages={messages} domainShort={domainShort} replies={replies} />));
    const node = host.firstElementChild as HTMLElement | null;
    if (!node) throw new Error(tr().ask.shareBar.failed);
    await document.fonts?.ready;
    await waitForImages(node);
    const height = node.offsetHeight;
    if (height > MAX_PIXELS_TALL) throw new ShareTooLongError();
    const scale = Math.max(1, Math.min(2, MAX_PIXELS_TALL / height));
    // Loaded on demand (only needed for export). System fonts only, so skip web-font embedding.
    const { domToBlob } = await import("modern-screenshot");
    return await domToBlob(node, { scale, backgroundColor: getShareBg(), type: "image/png", font: false });
  } finally {
    root.unmount();
    host.remove();
  }
}

const pad = (n: number) => String(n).padStart(2, "0");
export function shareFileName(d = new Date()) {
  return tr().ask.share.fileName(`${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}-${pad(d.getHours())}${pad(d.getMinutes())}`);
}

export function downloadImage(blob: Blob, filename = shareFileName()) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url; a.download = filename; a.style.display = "none";
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/**
 * Writes the PNG to the clipboard. Call synchronously from the click handler: the pending blob promise is handed to
 * ClipboardItem so user activation is kept. Falls back to a download when the clipboard is unavailable or refuses.
 * Render errors (e.g. ShareTooLongError) are re-thrown.
 */
export async function copyImage(blob: Promise<Blob>): Promise<"copied" | "downloaded"> {
  if (typeof ClipboardItem !== "undefined" && navigator.clipboard?.write) {
    try {
      await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
      return "copied";
    } catch { /* fall back to download below (re-throws if rendering itself failed) */ }
  }
  downloadImage(await blob);
  return "downloaded";
}
