import type { ReactNode } from "react";
import { BookMarked, Share } from "lucide-react";
import { useT } from "../../i18n";
import { useCopyFeedback } from "../../utils/common";
import { CopyIcon, Tooltip } from "../ui";

/** One button under a reply; `children` is its icon, with a word next to it where the icon is not enough. */
export function ReplyAction({ label, disabled, onClick, children }: { label: string; disabled?: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <Tooltip content={label}>
      <button
        type="button" disabled={disabled} onClick={onClick} aria-label={label}
        className="inline-flex items-center gap-1 rounded-chip px-1.5 py-1 text-xs text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none disabled:opacity-50"
      >
        {children}
      </button>
    </Tooltip>
  );
}

/** Copy, save as a note and share as an image: the same under every reply, in Ask Zeno and in agent sessions. */
export function ReplyActions({ text, onSaveNote, onShare }: {
  /** Empty when the reply only has an error: there is nothing to copy or save. */
  text: string;
  onSaveNote: () => void;
  onShare: () => void;
}) {
  const t = useT();
  const { copied, copy } = useCopyFeedback();
  return (
    <>
      {text.trim() && (
        <>
          <ReplyAction label={t.ask.copyAnswer} onClick={() => copy(text)}>
            <CopyIcon copied={copied} className="h-3.5 w-3.5" checkClassName="text-green" />
            <span>{copied ? t.ask.copied : t.ask.copy}</span>
          </ReplyAction>
          <ReplyAction label={t.notes.saveDialog.trigger} onClick={onSaveNote}><BookMarked className="h-3.5 w-3.5" aria-hidden="true" /></ReplyAction>
        </>
      )}
      <ReplyAction label={t.ask.shareAsImage} onClick={onShare}><Share className="h-3.5 w-3.5" aria-hidden="true" /></ReplyAction>
    </>
  );
}
