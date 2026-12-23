import { CornerDownLeft, Pencil, Rocket } from "lucide-react";
import { useT } from "../../i18n";
import { Tooltip } from "../ui";
import type { NextInputView } from "./nextInput";

/** Longer predictions may be cut off on a narrow pane, so they get a tooltip. */
const TOOLTIP_FROM_CHARS = 24;

export interface SessionNextInputProps {
  view: NextInputView | null;
  onSend: () => void;
  onEdit: (text: string) => void;
}

/** The predicted next input as one button (click = send). */
export function SessionNextInput({ view, onSend, onEdit }: SessionNextInputProps) {
  const tw = useT().todos.workbench;
  if (!view) return null;

  const Icon = view.release ? Rocket : CornerDownLeft;
  return (
    <div className="mb-2 flex items-center gap-1">
      <Tooltip content={view.text} disabled={view.text.length < TOOLTIP_FROM_CHARS}>
        <button
          type="button"
          onClick={onSend}
          className={`inline-flex h-8 min-w-0 items-center gap-1.5 rounded-lg border px-3 text-xs font-medium transition focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none active:scale-[0.98] ${
            view.release
              ? "border-amber-200/90 bg-amber-50/80 text-amber-900 hover:bg-amber-100/80"
              : "border-line bg-surface text-ink hover:bg-hover-2"
          }`}
        >
          <Icon className={`h-3.5 w-3.5 shrink-0 ${view.release ? "" : "text-ink-3"}`} aria-hidden="true" />
          <span className="truncate">{view.text}</span>
        </button>
      </Tooltip>
      <Tooltip content={tw.nextEdit}>
        <button
          type="button"
          onClick={() => onEdit(view.text)}
          aria-label={tw.nextEdit}
          className="flex size-8 shrink-0 items-center justify-center rounded-lg text-ink-3 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none"
        >
          <Pencil className="h-3.5 w-3.5" aria-hidden="true" />
        </button>
      </Tooltip>
    </div>
  );
}
