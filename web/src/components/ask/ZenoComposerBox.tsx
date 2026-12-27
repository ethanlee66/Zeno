import {
  useEffect, useRef,
  type ClipboardEvent, type KeyboardEvent, type ReactNode, type RefObject,
} from "react";
import { ArrowUp, Loader2 } from "lucide-react";
import { useT } from "../../i18n";
import { Tooltip } from "../ui";

export interface ZenoComposerBoxProps {
  variant?: "welcome" | "thread";
  value: string;
  onChange: (next: string) => void;
  /** `alt`: ⌘/Ctrl+Enter */
  onSubmit: (alt?: boolean) => void;
  placeholder: string;
  ariaLabel?: string;
  disabled?: boolean;
  canSend?: boolean;
  busy?: boolean;
  streaming?: boolean;
  sendTooltip?: string;
  inputRef?: RefObject<HTMLTextAreaElement | null>;
  onPaste?: (e: ClipboardEvent<HTMLTextAreaElement>) => void;
  onEscape?: () => void;
  topSlot?: ReactNode;
  leftActions?: ReactNode;
  /** Extra controls placed immediately to the left of the send/stop button. */
  rightExtra?: ReactNode;
  /** Custom right-side controls (e.g. Ask Zeno's stop + steer split button while streaming); defaults to the standard circular send button. */
  rightActions?: ReactNode;
}

export function ZenoComposerBox({
  variant = "thread",
  value,
  onChange,
  onSubmit,
  placeholder,
  ariaLabel,
  disabled = false,
  canSend,
  busy = false,
  streaming = false,
  sendTooltip,
  inputRef,
  onPaste,
  onEscape,
  topSlot,
  leftActions,
  rightExtra,
  rightActions,
}: ZenoComposerBoxProps) {
  const t = useT().ask.composer;
  const localRef = useRef<HTMLTextAreaElement>(null);
  const taRef = inputRef ?? localRef;
  const effectiveCanSend = canSend ?? (Boolean(value.trim()) && !disabled && !busy);
  const isWelcome = variant === "welcome";

  useEffect(() => {
    const el = taRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
  }, [value, taRef]);

  function handleKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      if (effectiveCanSend) onSubmit(e.metaKey || e.ctrlKey);
      return;
    }
    if (e.key === "Escape" && onEscape) {
      e.preventDefault();
      e.stopPropagation();
      onEscape();
    }
  }

  return (
    <div className={`bui-composer ${streaming ? "bui-composer-streaming" : ""}`}>
      {topSlot}
      <textarea
        ref={taRef}
        rows={isWelcome ? 3 : 1}
        value={value}
        disabled={disabled}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={handleKeyDown}
        onPaste={onPaste}
        placeholder={placeholder}
        aria-label={ariaLabel}
        className={`w-full resize-none border-0 bg-transparent text-sm leading-relaxed text-ink placeholder:text-ink-3 focus-visible:outline-none ${
          isWelcome ? "min-h-[76px] px-4 pt-3.5 pb-1" : "max-h-[160px] min-h-[38px] px-4 pt-3 pb-1"
        }`}
      />
      <div className="flex items-center justify-between gap-2 px-3 pb-2.5 pt-1">
        <div className="flex min-w-0 flex-wrap items-center gap-1">
          {leftActions}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {rightExtra}
          {rightActions ?? (
            <Tooltip content={sendTooltip ?? t.send} shortcut={busy ? undefined : "Enter"}>
              <button
                type="button"
                disabled={!effectiveCanSend}
                onClick={() => onSubmit(false)}
                aria-label={sendTooltip ?? t.send}
                className="flex size-8 shrink-0 items-center justify-center rounded-full bg-accent text-[var(--text-on-accent)] transition hover:opacity-90 active:scale-[0.94] disabled:cursor-default disabled:bg-hover-2 disabled:text-ink-3"
              >
                {busy ? <Loader2 className="h-4 w-4 animate-spin" /> : <ArrowUp className="h-4 w-4" />}
              </button>
            </Tooltip>
          )}
        </div>
      </div>
    </div>
  );
}
