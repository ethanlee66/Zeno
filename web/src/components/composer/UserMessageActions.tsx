import { Pencil } from "lucide-react";
import { useT } from "../../i18n";
import { formatStamp, useCopyFeedback } from "../../utils/common";
import { Button, CopyIcon, Tooltip } from "../ui";

/** Time, copy and edit under the owner's message; shown while the pointer or the focus is in its `group`. */
export function UserMessageActions({ text, at, onEdit, editDisabled = false }: {
  text: string; at?: string;
  /** Missing when the message cannot be changed. */
  onEdit?: () => void;
  editDisabled?: boolean;
}) {
  const t = useT().ask;
  const { copied, copy } = useCopyFeedback();
  const clock = formatStamp(at);
  return (
    <div className="flex h-7 items-center gap-0.5 text-xs text-ink-3 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
      {clock && <time className="px-1 tabular-nums">{clock}</time>}
      {text && (
        <Tooltip content={copied ? t.copied : t.copyQuestion}>
          <Button variant="ghost" size="icon-xs" onClick={() => copy(text)} aria-label={t.copyQuestion}>
            <CopyIcon copied={copied} className="h-3.5 w-3.5" checkClassName="text-green" />
          </Button>
        </Tooltip>
      )}
      {onEdit && (
        <Tooltip content={t.edit.editSent}>
          <Button variant="ghost" size="icon-xs" disabled={editDisabled} onClick={onEdit} aria-label={t.edit.editSent}>
            <Pencil className="h-3.5 w-3.5" aria-hidden="true" />
          </Button>
        </Tooltip>
      )}
    </div>
  );
}
