import { useState, type ReactNode } from "react";
import { ArrowUpRight, ChevronDown, MessageCircle, Pencil } from "lucide-react";
import { useT } from "../../i18n";
import type { TodoCard } from "../../types";
import { cn } from "../../utils/cn";
import { renderInlineRich } from "../../utils/richText";
import { actionTarget, cardLead, cardParts, leadTime } from "../../utils/todoCard";
import type { CodeChanges } from "../changes/useCodeChanges";
import { LineCounts } from "../changes/LineCounts";
import { Button, Collapsible, CopyIcon, Tooltip } from "../ui";
import { ZenoLogo } from "../ZenoLogo";
import { RepoFiles, TodoCardActions } from "./TodoCardActions";

/** Files named per repository; the window has them all. */
const FILES_SHOWN = 4;
const LINK_CLS = "font-medium text-blue-600 transition hover:text-blue-700 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none";
const Heading = ({ children }: { children: ReactNode }) => <h3 className="text-xs font-medium text-ink-3">{children}</h3>;

/** Who asked, where and when; the chat opens there or shows the message here. */
function LeadLine({ card, onMsg }: { card: TodoCard; onMsg: (id: string) => void }) {
  const tc = useT().todos.card;
  const { sender, when, chat, direct, url } = cardLead(card, new Date());
  const messageId = card.lead.message_id;
  const place = direct ? tc.direct : chat;
  const label = <><MessageCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" /><span className="truncate">{place}</span></>;
  const linkCls = cn(LINK_CLS, "inline-flex min-w-0 items-center gap-1 rounded-sm");
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-0.5 text-xs text-ink-3">
      {sender && <span className="font-medium text-ink-2">@{sender}</span>}
      {place && (
        <Tooltip content={url ? tc.openChat : tc.showMessage}>
          {url
            ? <a href={url} target="_blank" rel="noreferrer" className={linkCls}>{label}</a>
            : <button type="button" onClick={() => onMsg(messageId)} className={linkCls}>{label}</button>}
        </Tooltip>
      )}
      {when && <span className="tabular-nums">{when}</span>}
    </div>
  );
}

/** The files the agent has really changed, by repository. */
function ChangedFiles({ changes }: { changes: CodeChanges }) {
  const tc = useT().todos.card;
  const { repos, totals, show } = changes;
  if (totals.files === 0) return null;
  return (
    <section className="space-y-1.5">
      <div className="flex items-center justify-between gap-3">
        <div className="flex items-center gap-2"><Heading>{tc.changed(totals.files)}</Heading><LineCounts {...totals} /></div>
        <Button variant="ghost" size="xs" onClick={show} className="-mr-2 text-ink-3">{tc.viewChanges}<ArrowUpRight className="h-3.5 w-3.5" aria-hidden="true" /></Button>
      </div>
      {repos.filter((r) => r.total_files > 0).map((r) => {
        const { files } = actionTarget({ files: r.files.slice(0, FILES_SHOWN).map((f) => f.path) });
        return <RepoFiles key={r.id} repo={r.name} files={files} more={r.total_files - files.length} />;
      })}
    </section>
  );
}

export interface TodoCardBubbleProps {
  card: TodoCard;
  title: ReactNode;
  changes: CodeChanges;
  /** A send is on its way, so no action can be started. */
  busy: boolean;
  /** Links and later progress. */
  children?: ReactNode;
  /** The original message and what else was noted, folded away. */
  original: ReactNode;
  onAction: (id: string) => Promise<void>;
  onCopyReply: () => void;
  onEditReply: () => void;
  onMsg: (id: string) => void;
}

/** An open to-do as a message from Zeno: where it stands, what Zeno can take over and the reply it has drafted. */
export function TodoCardBubble({ card, title, changes, busy, children, original, onAction, onCopyReply, onEditReply, onMsg }: TodoCardBubbleProps) {
  const tc = useT().todos.card;
  const [showOriginal, setShowOriginal] = useState(false);
  const parts = cardParts(card);
  const { draft, replied } = card;
  const written = leadTime(card.written_at, new Date());

  return (
    <article className="zeno-detail-enter flex items-start gap-2.5 sm:gap-3">
      <div className="shrink-0 pt-0.5"><ZenoLogo size={28} trackCursor={false} /></div>
      <div className="min-w-0 flex-1 space-y-5 rounded-xl border border-line bg-inset px-4 py-3.5 sm:px-5 sm:py-4">
        <div className="space-y-2">
          <div className="space-y-1">
            {title}
            <LeadLine card={card} onMsg={onMsg} />
          </div>
          <p className="text-sm leading-[1.75] break-words whitespace-pre-line text-ink">{renderInlineRich(card.body.trim(), onMsg)}</p>
          {parts.replied && replied && (
            <p className="text-sm leading-[1.7] break-words text-ink-3">
              {tc.replied(replied.text.trim())}
              {" · "}
              <button type="button" onClick={() => onMsg(replied.message_id)} className={LINK_CLS}>{tc.viewReply}</button>
            </p>
          )}
        </div>

        <ChangedFiles changes={changes} />

        {parts.actions && (
          <section className="space-y-1">
            <Heading>{tc.actions}</Heading>
            <TodoCardActions actions={card.actions} busy={busy} onAction={onAction} />
          </section>
        )}

        {parts.reply && draft && (
          <section className="space-y-1.5">
            <div className="flex items-center justify-between gap-3">
              <Heading>{tc.reply(draft.to.trim() || card.lead.sender.trim())}</Heading>
              <div className="-mr-2 flex shrink-0 items-center gap-0.5">
                <Button variant="ghost" size="xs" onClick={onCopyReply}>
                  <CopyIcon copied={draft.status === "copied"} className="h-3 w-3" />{tc.copy}
                </Button>
                <Button variant="ghost" size="xs" onClick={onEditReply}><Pencil className="h-3 w-3" />{tc.edit}</Button>
              </div>
            </div>
            <p className="border-l-2 border-line-strong pl-3 text-sm leading-[1.75] break-words whitespace-pre-wrap text-ink">{draft.text}</p>
          </section>
        )}

        {children}

        <div>
          <div className="flex items-center justify-between gap-3 text-xs text-ink-3">
            <button
              type="button"
              aria-expanded={showOriginal}
              onClick={() => setShowOriginal((v) => !v)}
              className="inline-flex items-center gap-1 rounded-md font-medium transition hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
            >
              {tc.original}
              <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", showOriginal && "rotate-180")} aria-hidden="true" />
            </button>
            <span className="tabular-nums">{changes.running ? tc.updatesLater : written && tc.updated(written)}</span>
          </div>
          <Collapsible open={showOriginal} mountOnFirstOpen><div className="space-y-3 pt-2.5">{original}</div></Collapsible>
        </div>
      </div>
    </article>
  );
}
