import { useState, type ReactNode } from "react";
import { ArrowRight, Check, ChevronDown, Loader2, MessageCircle, Pencil, ThumbsDown, ThumbsUp } from "lucide-react";
import { useT } from "../../i18n";
import type { TodoCard, TodoCardReason, TodoCardVote } from "../../types";
import { cn } from "../../utils/cn";
import { renderInlineRich } from "../../utils/richText";
import { cardLead, cardParts } from "../../utils/todoCard";
import { Button, Collapsible, CopyIcon, Popover, PopoverContent, PopoverTrigger, Tooltip } from "../ui";
import { ZenoLogo } from "../ZenoLogo";

const REASONS: TodoCardReason[] = ["not_a_todo", "bad_actions", "bad_reply", "wrong_facts"];
const LINK_CLS = "font-medium text-blue-600 transition hover:text-blue-700 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none";
const Heading = ({ children }: { children: ReactNode }) => <h3 className="text-sm font-semibold text-ink">{children}</h3>;

function LeadLine({ card, onMsg }: { card: TodoCard; onMsg: (id: string) => void }) {
  const tc = useT().todos.card;
  const { sender, when, chat, direct, url } = cardLead(card, new Date());
  const messageId = card.lead.message_id;
  const label = (
    <>
      <MessageCircle className="mr-1 inline h-3.5 w-3.5 align-[-2px]" aria-hidden="true" />
      {direct ? tc.direct : chat}
    </>
  );
  return (
    <p className="text-sm leading-[1.8] break-words whitespace-pre-line text-ink">
      {sender && <span className="font-medium text-blue-600">@{sender} </span>}
      {when && <span className="tabular-nums">{when} </span>}
      {(direct || chat) && (
        <>
          {tc.chatOpen}
          <Tooltip content={url ? tc.openChat : tc.showMessage}>
            {url
              ? <a href={url} target="_blank" rel="noreferrer" className={LINK_CLS}>{label}</a>
              : <button type="button" onClick={() => onMsg(messageId)} className={cn(LINK_CLS, "inline text-left")}>{label}</button>}
          </Tooltip>
          {tc.chatClose}
        </>
      )}
      {renderInlineRich(card.body.trim(), onMsg)}
    </p>
  );
}

function CardVotes({ feedback, onVote }: { feedback: TodoCard["feedback"]; onVote: (vote: TodoCardVote | null, reason?: TodoCardReason) => void }) {
  const tc = useT().todos.card;
  const [open, setOpen] = useState(false);
  const up = feedback?.vote === "up", down = feedback?.vote === "down";
  return (
    <div className="-mb-1 -ml-1.5 flex items-center gap-0.5">
      <Tooltip content={tc.voteUp}>
        <Button variant="ghost" size="icon-sm" aria-label={tc.voteUp} aria-pressed={up} onClick={() => onVote(up ? null : "up")} className={up ? "text-brand-ink" : "text-ink-3"}>
          <ThumbsUp className={cn("h-3.5 w-3.5", up && "fill-current")} />
        </Button>
      </Tooltip>
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild>
          <Button variant="ghost" size="icon-sm" aria-label={tc.voteDown} aria-pressed={down} className={down ? "text-brand-ink" : "text-ink-3"}>
            <ThumbsDown className={cn("h-3.5 w-3.5", down && "fill-current")} />
          </Button>
        </PopoverTrigger>
        <PopoverContent align="start" className="w-52 p-1.5">
          <p className="px-2 pt-1 pb-1.5 font-medium text-stone-500">{tc.reasonTitle}</p>
          {REASONS.map((reason) => {
            const chosen = down && feedback?.reason === reason;
            return (
              <Button
                key={reason}
                variant="ghost"
                size="sm"
                aria-pressed={chosen}
                onClick={() => { setOpen(false); onVote(chosen ? null : "down", chosen ? undefined : reason); }}
                className="w-full justify-between text-xs"
              >
                {tc.reasons[reason]}
                {chosen && <Check className="h-3.5 w-3.5 text-brand-ink" aria-hidden="true" />}
              </Button>
            );
          })}
        </PopoverContent>
      </Popover>
    </div>
  );
}

export interface TodoCardBubbleProps {
  card: TodoCard;
  title: ReactNode;
  /** A send is on its way, so no action can be started. */
  busy: boolean;
  /** Links and later progress. */
  children?: ReactNode;
  /** The original message and what else was noted, folded away. */
  original: ReactNode;
  onAction: (id: string) => Promise<void>;
  onCopyReply: () => void;
  onEditReply: () => void;
  onVote: (vote: TodoCardVote | null, reason?: TodoCardReason) => void;
  onMsg: (id: string) => void;
}

/** An open to-do as a message from Zeno: what is asked, what it can take over and the reply it has drafted. */
export function TodoCardBubble({ card, title, busy, children, original, onAction, onCopyReply, onEditReply, onVote, onMsg }: TodoCardBubbleProps) {
  const tc = useT().todos.card;
  const [starting, setStarting] = useState<string | null>(null);
  const [showOriginal, setShowOriginal] = useState(false);
  const parts = cardParts(card);
  const { draft, replied } = card;

  async function start(id: string) {
    setStarting(id);
    try { await onAction(id); } finally { setStarting(null); }
  }

  return (
    <article className="zeno-detail-enter flex items-start gap-2.5 sm:gap-3">
      <div className="shrink-0 pt-0.5"><ZenoLogo size={28} trackCursor={false} /></div>
      <div className="min-w-0 flex-1 space-y-4 rounded-xl border border-line bg-inset px-4 py-3.5 sm:px-5 sm:py-4">
        <div className="space-y-1.5">
          {title}
          <LeadLine card={card} onMsg={onMsg} />
        </div>

        {parts.actions && (
          <section className="space-y-2">
            <Heading>{tc.actions}</Heading>
            <div className="flex flex-col items-start gap-2">
              {card.actions.filter((a) => a.text.trim()).map((a) => (
                <button
                  key={a.id}
                  type="button"
                  disabled={busy || Boolean(a.used_at)}
                  onClick={() => void start(a.id)}
                  className={cn(
                    "inline-flex max-w-full items-center gap-2.5 rounded-lg border px-3.5 py-2 text-left text-sm transition focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none",
                    a.used_at ? "border-line text-ink-3" : "border-line-strong bg-surface text-ink enabled:hover:bg-hover enabled:active:scale-[0.99]",
                  )}
                >
                  <span className="min-w-0 break-words">{a.text}</span>
                  {a.used_at ? <Check className="h-3.5 w-3.5 shrink-0" role="img" aria-label={tc.actionUsed} />
                    : starting === a.id ? <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-ink-3" aria-hidden="true" />
                      : <ArrowRight className="h-3.5 w-3.5 shrink-0 text-ink-3" aria-hidden="true" />}
                </button>
              ))}
            </div>
          </section>
        )}

        {parts.reply && draft && (
          <section className="space-y-2">
            <Heading>{tc.reply(draft.to.trim() || card.lead.sender.trim())}</Heading>
            <div className="rounded-lg bg-surface px-3.5 pt-3 pb-2">
              <p className="text-sm leading-[1.75] break-words whitespace-pre-wrap text-ink">{draft.text}</p>
              <div className="mt-2 -ml-2 flex items-center gap-1">
                <Button variant="ghost" size="xs" onClick={onCopyReply}>
                  <CopyIcon copied={draft.status === "copied"} className="h-3 w-3" />{tc.copy}
                </Button>
                <Button variant="ghost" size="xs" onClick={onEditReply}><Pencil className="h-3 w-3" />{tc.edit}</Button>
              </div>
            </div>
          </section>
        )}

        {parts.replied && replied && (
          <p className="text-sm leading-[1.7] break-words text-ink-3">
            {tc.replied(replied.text.trim())}
            {" · "}
            <button type="button" onClick={() => onMsg(replied.message_id)} className={LINK_CLS}>{tc.viewReply}</button>
          </p>
        )}

        {children}

        {original && (
          <div>
            <button
              type="button"
              aria-expanded={showOriginal}
              onClick={() => setShowOriginal((v) => !v)}
              className="inline-flex items-center gap-1 rounded-md text-xs font-medium text-ink-3 transition hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
            >
              {tc.original}
              <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", showOriginal && "rotate-180")} aria-hidden="true" />
            </button>
            <Collapsible open={showOriginal} mountOnFirstOpen><div className="space-y-3 pt-2.5">{original}</div></Collapsible>
          </div>
        )}

        <CardVotes feedback={card.feedback} onVote={onVote} />
      </div>
    </article>
  );
}
