import { Fragment, memo, useMemo, useState, type ReactNode } from "react";
import {
  AlertCircle, ExternalLink, Loader2, Maximize2, PenLine, RotateCcw,
} from "lucide-react";
import { useT } from "../../i18n";
import { filePreviewBus } from "../../utils/filePreviewBus";
import { AgentProcessPanel } from "../ask/AgentProcessPanel";
import { SelectableRow } from "../ask/SelectableRow";
import { cn } from "../../utils/cn";
import { AttachmentTile } from "../AttachmentTile";
import { ReplyAction, ReplyActions } from "../composer/ReplyActions";
import { UserMessageActions } from "../composer/UserMessageActions";
import { HtmlViews } from "../html-view/HtmlViews";
import { MarkdownBody } from "../MarkdownBody";
import { useReplyImages, type ReplyImages } from "../ReplyPictures";
import { attachmentDetail, thumbUrlOf } from "../todo-workbench/TodoAttachmentStrip";
import type { LogoSign } from "../../logo/logoLine";
import { ZenoLogo } from "../ZenoLogo";
import { useBot } from "../ask/crews/crewLooks";
import { Button, Tooltip } from "../ui";
import { extractDraftCandidate } from "./draftExtract";
import { messageRowId } from "./shareTurns";
import type { SessionTurnItem } from "./sessionTypes";
import type { TurnPart } from "./turnParts";
import type { ShareRows } from "./useSessionShare";

/** Puts the reply draft inside a reply into the draft of the to-do; nothing when it holds none. */
function FillDraftAction({ text, onApplyDraft }: { text: string; onApplyDraft: (draftText: string) => Promise<void> | void }) {
  const tw = useT().todos.workbench;
  const [filling, setFilling] = useState(false);
  const candidate = useMemo(() => extractDraftCandidate(text), [text]);
  if (!candidate) return null;

  async function fill(draftText: string) {
    setFilling(true);
    try {
      await onApplyDraft(draftText);
    } finally {
      setFilling(false);
    }
  }

  return (
    <ReplyAction label={tw.fillDraftTip} disabled={filling} onClick={() => void fill(candidate)}>
      {filling ? <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" /> : <PenLine className="h-3.5 w-3.5" aria-hidden="true" />}
      <span>{tw.fillDraft}</span>
    </ReplyAction>
  );
}

/** What the agent had done and said when the owner's next message joined the turn. */
function EarlierPart({ part, sessionId, images, onPickReply, onMessageId, onSaveNote, onShare }: {
  part: TurnPart;
  sessionId?: string;
  images?: ReplyImages;
  onPickReply?: (text: string) => void;
  onMessageId?: (id: string) => void;
  onSaveNote: () => void;
  onShare: () => void;
}) {
  const { look } = useBot();
  return (
    <article className="flex items-start gap-2.5 sm:gap-3">
      <div className="shrink-0 pt-0.5"><ZenoLogo size={28} look={look} trackCursor={false} /></div>
      <div className="min-w-0 flex-1 space-y-2.5 pt-0.5">
        <AgentProcessPanel toolCalls={part.toolCalls} thoughts={part.thoughts} running={false} hasText={Boolean(part.text)} hasError={false} />
        <HtmlViews toolCalls={part.toolCalls} sessionId={sessionId} onReply={onPickReply} />
        {part.text && (
          <>
            <MarkdownBody markdown={part.text} onMessageId={onMessageId} images={images} className="text-sm leading-[1.7] text-ink" />
            <footer className="flex items-center gap-1 pt-0.5"><ReplyActions text={part.text} onSaveNote={onSaveNote} onShare={onShare} /></footer>
          </>
        )}
      </div>
    </article>
  );
}

export interface SessionTurnRowProps {
  turn: SessionTurnItem;
  /** Names the turn within the whole thread. */
  turnId: string;
  share: ShareRows;
  onSaveNote: (body: string, userText: string) => void;
  turnRunning: boolean;
  sessionId?: string;
  /** Puts an answer picked on a shown page into the message box. */
  onPickReply?: (text: string) => void;
  isLatestTurn: boolean;
  activeError?: string;
  canOpenExternal?: boolean;
  extraFooterActions?: ReactNode;
  onMessageId?: (id: string) => void;
  onApplyDraft?: (text: string) => Promise<void> | void;
  onOpenExternal?: () => void;
  onOpenFullLog?: () => void;
  /** Sends the turn's message again (failed turns only). */
  onRetry?: (resend: NonNullable<SessionTurnItem["resend"]>) => void;
  /** Opens the turn's message in the message box to change it. */
  onEdit?: (turn: SessionTurnItem) => void;
  editDisabled: boolean;
  /** What a change of an earlier message, or of this one, would remove. */
  faded?: "answer" | "all";
}

export const SessionTurnRow = memo(function SessionTurnRow({
  turn,
  turnId,
  share,
  onSaveNote,
  turnRunning,
  sessionId,
  onPickReply,
  isLatestTurn,
  activeError,
  canOpenExternal,
  extraFooterActions,
  onMessageId,
  onApplyDraft,
  onOpenExternal,
  onOpenFullLog,
  onRetry,
  onEdit,
  editDisabled,
  faded,
}: SessionTurnRowProps) {
  const t = useT();
  const tw = t.todos.workbench;
  const bot = useBot();
  const previewableItems = useMemo(
    () => turn.previewItems.filter((it) => Boolean(it.target || it.localPreviewUrl || it.localFile)),
    [turn.previewItems],
  );
  const images = useReplyImages(sessionId, turn.images, turnRunning);
  let sign: LogoSign | null = null;
  if (!turnRunning) sign = activeError ? "failed" : "done";
  const selectable = (side: "ask" | "answer", partId?: string) => {
    const id = messageRowId(turnId, side, partId);
    return { selecting: share.selected !== null, selectable: share.offered.has(id), selected: share.selected?.has(id) ?? false, onToggle: () => share.toggle(id) };
  };
  const shareReply = (partId?: string) => share.start(messageRowId(turnId, "answer", partId));

  return (
    <div className={cn("space-y-4 transition-opacity", faded === "all" && "opacity-40")}>
      {(turn.userText || turn.previewItems.length > 0) && (
        <SelectableRow {...selectable("ask")}>
          <div className="group flex flex-col items-end gap-1.5">
            {turn.previewItems.length > 0 && (
              <div className="flex max-w-[90%] flex-wrap justify-end gap-2">
                {turn.previewItems.map((attItem) => {
                  const previewIdx = previewableItems.indexOf(attItem);
                  return (
                    <AttachmentTile
                      key={attItem.key}
                      name={attItem.name}
                      detail={attachmentDetail(attItem.size, attItem.badge)}
                      imageUrl={thumbUrlOf(attItem)}
                      openLabel={tw.previewAttachment(attItem.name)}
                      onOpen={previewIdx < 0 ? undefined : () => filePreviewBus.open({ items: previewableItems, index: previewIdx })}
                    />
                  );
                })}
              </div>
            )}
            {turn.userText && (turn.saidBy === "event"
              ? <p className="max-w-[90%] whitespace-pre-line pr-1 text-right text-xs text-ink-3">{turn.userText}</p>
              : <div className="bui-user-bubble">{turn.userText}</div>)}
            {turn.saidBy !== "event" && (
              <div className="-mt-0.5 flex items-center gap-1">
                <UserMessageActions
                  text={turn.userText} at={turn.userAt} editDisabled={editDisabled}
                  onEdit={onEdit && turn.editable && turn.resend && !faded ? () => onEdit(turn) : undefined}
                />
                {turn.saidBy === "chat" && !bot.own?.includes(turn.userText) && <span className="pr-1 text-xs text-ink-3">{bot.via ?? t.ask.topics.viaZeno}</span>}
              </div>
            )}
          </div>
        </SelectableRow>
      )}

      {turn.before.length > 0 && (
        <div className={cn("space-y-4 transition-opacity", faded === "answer" && "opacity-40")}>
          {turn.before.map((part) => (
            <Fragment key={part.id}>
              {(part.text || part.toolCalls.length > 0 || part.thoughts.length > 0) && (
                <SelectableRow {...selectable("answer", part.id)}>
                  <EarlierPart
                    part={part} sessionId={sessionId} images={images} onPickReply={onPickReply} onMessageId={onMessageId}
                    onSaveNote={() => onSaveNote(part.text, turn.userText)} onShare={() => shareReply(part.id)}
                  />
                </SelectableRow>
              )}
              <SelectableRow {...selectable("ask", part.id)}>
                <div className="group flex flex-col items-end gap-1">
                  <div className="bui-user-bubble">{part.said}</div>
                  <UserMessageActions text={part.said} at={part.at} />
                </div>
              </SelectableRow>
            </Fragment>
          ))}
        </div>
      )}

      <SelectableRow {...selectable("answer")}>
        <article className={cn("flex items-start gap-2.5 transition-opacity sm:gap-3", faded === "answer" && "opacity-40")}>
          <div className="shrink-0 pt-0.5">
            <ZenoLogo
              size={28}
              look={bot.look}
              animated={turnRunning}
              busy={turnRunning}
              sign={sign}
              trackCursor={false}
            />
          </div>
          <div className={`min-w-0 flex-1 space-y-2.5 ${!turnRunning ? "pt-0.5" : ""}`}>
            <AgentProcessPanel
              toolCalls={turn.toolCalls}
              thoughts={turn.thoughts}
              running={turnRunning}
              hasText={Boolean(turn.assistantText)}
              hasError={Boolean(activeError)}
              durationSeconds={!turnRunning ? turn.durationSeconds : undefined}
              startedAt={turn.startedAt}
            />

            <HtmlViews toolCalls={turn.toolCalls} sessionId={sessionId} onReply={onPickReply} />

            {turn.assistantText && (
              <div className="min-w-0">
                <MarkdownBody
                  markdown={turn.assistantText}
                  onMessageId={onMessageId}
                  images={images}
                  className="text-sm leading-[1.7] text-ink"
                />
                {turnRunning && <span aria-hidden="true" className="bui-caret" />}
              </div>
            )}

            {!turnRunning && activeError && (
              <div role="alert" className="flex items-start gap-2 rounded-card border border-rose-200 bg-red-tint px-3.5 py-2.5 text-xs leading-relaxed text-red">
                <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                <span className="min-w-0 flex-1 break-words">{activeError}</span>
                {onRetry && turn.resend && (
                  <Button variant="ghost" size="xs" onClick={() => onRetry(turn.resend!)} className="-my-1 shrink-0">
                    <RotateCcw className="h-3 w-3" aria-hidden="true" />
                    {tw.retry}
                  </Button>
                )}
              </div>
            )}

            {!turnRunning && (turn.assistantText || activeError || isLatestTurn) && (
              <footer className="flex flex-wrap items-center gap-2 pt-0.5 text-xs text-ink-3">
                {(turn.assistantText || activeError) && (
                  <span className="inline-flex items-center gap-1">
                    <ReplyActions text={turn.assistantText} onSaveNote={() => onSaveNote(turn.assistantText, turn.userText)} onShare={() => shareReply()} />
                    {onApplyDraft && <FillDraftAction text={turn.assistantText} onApplyDraft={onApplyDraft} />}
                  </span>
                )}
                {extraFooterActions}
                {isLatestTurn && (canOpenExternal || onOpenFullLog) && (
                  <span className="ml-auto flex items-center gap-1">
                    {canOpenExternal && onOpenExternal && (
                      <button
                        type="button"
                        onClick={onOpenExternal}
                        className="inline-flex items-center gap-1 rounded-chip px-1.5 py-1 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                      >
                        <span>{tw.openExternal}</span>
                        <ExternalLink className="h-3 w-3" aria-hidden="true" />
                      </button>
                    )}
                    {onOpenFullLog && (
                      <Tooltip content={tw.openFullLog}>
                        <button
                          type="button"
                          aria-label={tw.openFullLog}
                          onClick={onOpenFullLog}
                          className="inline-flex items-center gap-1 rounded-chip px-1.5 py-1 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                        >
                          <Maximize2 className="h-3.5 w-3.5" aria-hidden="true" />
                          <span>{tw.openFullLog}</span>
                        </button>
                      </Tooltip>
                    )}
                  </span>
                )}
              </footer>
            )}
          </div>
        </article>
      </SelectableRow>
    </div>
  );
});
