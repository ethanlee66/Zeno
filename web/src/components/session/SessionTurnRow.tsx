import { memo, useMemo, useState, type ReactNode } from "react";
import {
  AlertCircle, ExternalLink, FileText, GitBranch,
  Image as ImageIcon, Loader2, Maximize2, PenLine,
} from "lucide-react";
import { useT } from "../../i18n";
import { useCopyFeedback } from "../../utils/common";
import { filePreviewBus } from "../../utils/filePreviewBus";
import { AgentProcessPanel } from "../ask/AgentProcessPanel";
import { formatBytes } from "../ask/chatAttachments";
import { ProviderIcon } from "../ask/engineDisplay";
import { MarkdownBody } from "../MarkdownBody";
import { isImageFileName } from "../todo-workbench/TodoAttachmentStrip";
import { ZenoLogo } from "../ZenoLogo";
import { CopyIcon, Tooltip } from "../ui";
import { extractDraftCandidate } from "./draftExtract";
import type { SessionTurnItem } from "./sessionTypes";

function TurnCopyAndDraftBar({
  text,
  onApplyDraft,
}: {
  text: string;
  onApplyDraft?: (draftText: string) => Promise<void> | void;
}) {
  const t = useT();
  const ta = t.ask;
  const tw = t.todos.workbench;
  const { copied, copy } = useCopyFeedback();
  const [filling, setFilling] = useState(false);
  const candidate = useMemo(() => extractDraftCandidate(text), [text]);
  if (!text.trim()) return null;

  async function handleFill() {
    if (!onApplyDraft || !candidate || filling) return;
    setFilling(true);
    try {
      await onApplyDraft(candidate);
    } finally {
      setFilling(false);
    }
  }

  return (
    <span className="inline-flex items-center gap-1">
      <Tooltip content={ta.copyContent}>
        <button
          type="button"
          onClick={() => copy(text)}
          aria-label={ta.copyContent}
          className="inline-flex items-center gap-1 rounded-chip px-1.5 py-1 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
        >
          <CopyIcon copied={copied} className="h-3.5 w-3.5" checkClassName="text-green" />
          <span>{copied ? ta.copied : ta.copy}</span>
        </button>
      </Tooltip>
      {onApplyDraft && candidate && (
        <Tooltip content={tw.fillDraftTip}>
          <button
            type="button"
            disabled={filling}
            onClick={() => void handleFill()}
            aria-label={tw.fillDraftTip}
            className="inline-flex items-center gap-1 rounded-chip px-1.5 py-1 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none disabled:opacity-50"
          >
            {filling ? <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" /> : <PenLine className="h-3.5 w-3.5" aria-hidden="true" />}
            <span>{tw.fillDraft}</span>
          </button>
        </Tooltip>
      )}
    </span>
  );
}

export interface SessionTurnRowProps {
  turn: SessionTurnItem;
  turnRunning: boolean;
  isLatestTurn: boolean;
  activeError?: string;
  branchOrWorkspace?: string;
  rawProvider?: string;
  runnerBadge?: string;
  canOpenExternal?: boolean;
  extraFooterActions?: ReactNode;
  onMessageId?: (id: string) => void;
  onApplyDraft?: (text: string) => Promise<void> | void;
  onOpenExternal?: () => void;
  onOpenFullLog?: () => void;
}

export const SessionTurnRow = memo(function SessionTurnRow({
  turn,
  turnRunning,
  isLatestTurn,
  activeError,
  branchOrWorkspace,
  rawProvider,
  runnerBadge,
  canOpenExternal,
  extraFooterActions,
  onMessageId,
  onApplyDraft,
  onOpenExternal,
  onOpenFullLog,
}: SessionTurnRowProps) {
  const t = useT();
  const tw = t.todos.workbench;
  const previewableItems = useMemo(
    () => turn.previewItems.filter((it) => Boolean(it.target || it.localPreviewUrl || it.localFile)),
    [turn.previewItems],
  );

  return (
    <div className="space-y-4">
      {(turn.userText || turn.previewItems.length > 0) && (
        <div className="flex flex-col items-end gap-1.5">
          {turn.previewItems.length > 0 && (
            <div className="flex max-w-[90%] flex-wrap justify-end gap-1.5">
              {turn.previewItems.map((attItem) => {
                const isImg = isImageFileName(attItem.name);
                const sizeLabel = attItem.size > 0 ? formatBytes(attItem.size) : "";
                const previewIdx = previewableItems.findIndex((p) => p.key === attItem.key);
                if (previewIdx < 0) {
                  return (
                    <span
                      key={attItem.key}
                      className="inline-flex max-w-[240px] items-center gap-1.5 rounded-lg border border-border-subtle bg-surface px-2.5 py-1 text-xs text-ink shadow-2xs"
                    >
                      {isImg ? (
                        <ImageIcon className="h-3.5 w-3.5 shrink-0 text-ink-3" aria-hidden="true" />
                      ) : (
                        <FileText className="h-3.5 w-3.5 shrink-0 text-ink-3" aria-hidden="true" />
                      )}
                      <span className="truncate" title={attItem.name}>{attItem.name}</span>
                      {sizeLabel && <span className="shrink-0 font-mono text-2xs tabular-nums text-ink-3">{sizeLabel}</span>}
                    </span>
                  );
                }
                return (
                  <Tooltip key={attItem.key} content={tw.previewAttachment(attItem.name)}>
                    <button
                      type="button"
                      onClick={() => filePreviewBus.open({ items: previewableItems, index: previewIdx })}
                      aria-label={tw.previewAttachment(attItem.name)}
                      className="inline-flex max-w-[240px] cursor-pointer items-center gap-1.5 rounded-lg border border-border-subtle bg-surface px-2.5 py-1 text-xs text-ink shadow-2xs transition hover:bg-hover-2 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
                    >
                      {isImg ? (
                        <ImageIcon className="h-3.5 w-3.5 shrink-0 text-ink-3" aria-hidden="true" />
                      ) : (
                        <FileText className="h-3.5 w-3.5 shrink-0 text-ink-3" aria-hidden="true" />
                      )}
                      <span className="truncate" title={attItem.name}>{attItem.name}</span>
                      {sizeLabel && <span className="shrink-0 font-mono text-2xs tabular-nums text-ink-3">{sizeLabel}</span>}
                    </button>
                  </Tooltip>
                );
              })}
            </div>
          )}
          {turn.userText && <div className="bui-user-bubble">{turn.userText}</div>}
        </div>
      )}

      <article className="flex items-start gap-2.5 sm:gap-3">
        <div className="shrink-0 pt-0.5">
          <ZenoLogo
            key={turnRunning ? "run" : "idle"}
            size={28}
            animated={turnRunning}
            busy={turnRunning}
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
            defaultExpanded={isLatestTurn}
          />

          {turn.assistantText && (
            <div className="min-w-0">
              <MarkdownBody
                markdown={turn.assistantText}
                onMessageId={onMessageId}
                className="text-sm leading-[1.7] text-ink"
              />
              {turnRunning && <span aria-hidden="true" className="bui-caret" />}
            </div>
          )}

          {!turnRunning && activeError && (
            <div role="alert" className="flex items-start gap-2 rounded-card border border-rose-200 bg-red-tint px-3.5 py-2.5 text-xs leading-relaxed text-red">
              <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span className="min-w-0 break-words">{activeError}</span>
            </div>
          )}

          {!turnRunning && (turn.assistantText || isLatestTurn) && (
            <footer className="flex flex-wrap items-center gap-2 pt-0.5 text-xs text-ink-3">
              {turn.assistantText && (
                <TurnCopyAndDraftBar text={turn.assistantText} onApplyDraft={onApplyDraft} />
              )}
              {extraFooterActions}
              {isLatestTurn && branchOrWorkspace && (
                <span className="inline-flex items-center gap-1 rounded-chip border border-line bg-inset px-2 py-0.5 font-mono text-2xs text-ink-2">
                  <GitBranch className="h-3 w-3 shrink-0 opacity-70" aria-hidden="true" />
                  <span>{branchOrWorkspace}</span>
                </span>
              )}
              {isLatestTurn && rawProvider && runnerBadge && (
                <span className="inline-flex items-center gap-1 rounded-chip border border-line bg-inset px-2 py-0.5 text-2xs text-ink-3">
                  <ProviderIcon engine={rawProvider === "fast" || rawProvider === "fast_brain" ? "fast_brain" : "local_cli"} provider={rawProvider} size={12} />
                  <span>{runnerBadge}</span>
                </span>
              )}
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
    </div>
  );
});
