import {
  useEffect, useRef,
  type ClipboardEvent, type KeyboardEvent, type ReactNode, type RefObject,
} from "react";
import type { EditTarget } from "../composer/messageEdit";
import { SendStopButton } from "../composer/SendStopButton";
import type { SendAction } from "../composer/sendAction";

export interface ZenoComposerBoxProps {
  variant?: "welcome" | "thread";
  value: string;
  onChange: (next: string) => void;
  /** `alt`: ⌘/Ctrl+Enter */
  onSubmit: (alt?: boolean) => void;
  placeholder: string;
  ariaLabel?: string;
  disabled?: boolean;
  hasContent: boolean;
  canSend: boolean;
  uploading: boolean;
  sending?: boolean;
  /** A reply is being written. */
  running: boolean;
  stopping?: boolean;
  onStop: () => void;
  /** What sending does right now; `alt` as in `onSubmit`. */
  actionOf: (alt: boolean) => SendAction;
  /** Kind of message that is being changed here. */
  editing?: EditTarget["kind"];
  /** Opens the last queued message for changes; `false` when there is none. */
  onEditLast: () => boolean;
  inputRef?: RefObject<HTMLTextAreaElement | null>;
  onPaste?: (e: ClipboardEvent<HTMLTextAreaElement>) => void;
  onEscape?: () => void;
  topSlot?: ReactNode;
  leftActions?: ReactNode;
  /** Extra controls placed immediately to the left of the send/stop button. */
  rightExtra?: ReactNode;
}

export function ZenoComposerBox({
  variant = "thread",
  value,
  onChange,
  onSubmit,
  placeholder,
  ariaLabel,
  disabled = false,
  hasContent,
  canSend,
  uploading,
  sending = false,
  running,
  stopping = false,
  onStop,
  actionOf,
  editing,
  onEditLast,
  inputRef,
  onPaste,
  onEscape,
  topSlot,
  leftActions,
  rightExtra,
}: ZenoComposerBoxProps) {
  const localRef = useRef<HTMLTextAreaElement>(null);
  const taRef = inputRef ?? localRef;
  const isWelcome = variant === "welcome";

  useEffect(() => {
    const el = taRef.current;
    if (!el) return;
    const fit = () => {
      if (!el.clientWidth) return; // Hidden: it is measured once it shows again.
      el.style.height = "auto";
      el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    return () => ro.disconnect();
  }, [value, taRef]);

  function handleKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      if (canSend) onSubmit(e.metaKey || e.ctrlKey);
      return;
    }
    const el = e.currentTarget;
    if (e.key === "ArrowUp" && e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey && el.selectionStart === 0 && el.selectionEnd === 0) {
      if (onEditLast()) e.preventDefault();
      return;
    }
    if (e.key === "Escape" && onEscape) {
      e.preventDefault();
      e.stopPropagation();
      onEscape();
    }
  }

  return (
    <div className={`bui-composer ${running ? "bui-composer-streaming" : ""}`}>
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
          <SendStopButton
            running={running} editing={editing} hasContent={hasContent} canSend={canSend} uploading={uploading}
            sending={sending} stopping={stopping} actionOf={actionOf} onSend={onSubmit} onStop={onStop}
          />
        </div>
      </div>
    </div>
  );
}
