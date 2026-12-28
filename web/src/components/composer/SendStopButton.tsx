import { useRef, type MouseEvent } from "react";
import { ArrowUp, Check, CornerUpRight, ListPlus, Loader2, Square, type LucideIcon } from "lucide-react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import { modKey } from "../../utils/shortcuts";
import { Tooltip } from "../ui";
import type { EditTarget } from "./messageEdit";
import { useModifierHeld } from "./modifierHeld";
import type { SendAction } from "./sendAction";

const ICONS: Record<SendAction, LucideIcon> = { save: Check, send: ArrowUp, queue: ListPlus, steer: CornerUpRight, interrupt: CornerUpRight };
/** A second click meant for Stop must not land on what replaced it. */
const STOP_GUARD_MS = 500;

export interface SendStopButtonProps {
  running: boolean;
  /** Kind of message that is being changed. */
  editing?: EditTarget["kind"];
  hasContent: boolean;
  canSend: boolean;
  uploading: boolean;
  sending: boolean;
  stopping: boolean;
  /** `alt`: ⌘/Ctrl held. */
  actionOf: (alt: boolean) => SendAction;
  onSend: (alt: boolean) => void;
  onStop: () => void;
}

/** The one round button of a message box: stops the reply, or shows and does what Enter would do. */
export function SendStopButton({ running, editing, hasContent, canSend, uploading, sending, stopping, actionOf, onSend, onStop }: SendStopButtonProps) {
  const t = useT().ask.composer;
  const held = useModifierHeld();
  const stoppedAt = useRef(-Infinity);

  if (running && !editing && !hasContent) {
    const label = stopping ? t.stopping : t.stop;
    return (
      <Tooltip content={label}>
        <button
          type="button" disabled={stopping || sending} aria-label={label}
          onClick={(e) => { stoppedAt.current = e.timeStamp; onStop(); }}
          className="flex size-8 shrink-0 items-center justify-center rounded-full bg-rose-600 text-white transition hover:bg-rose-700 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none active:scale-[0.94] disabled:opacity-50"
        >
          {stopping ? <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" /> : <Square className="h-3 w-3 fill-current" aria-hidden="true" />}
        </button>
      </Tooltip>
    );
  }

  const labelOf = (action: SendAction) => (action === "save" ? t.save[editing ?? "queued"] : t[action]);
  const action = actionOf(held), other = actionOf(!held);
  const Icon = ICONS[action];
  const label = uploading ? t.uploading : labelOf(action);
  const mod = modKey();
  const otherHint = !uploading && other !== action ? `\n${held ? "" : `${mod} + `}Enter ${labelOf(other)}` : "";
  const click = (e: MouseEvent) => {
    if (e.timeStamp - stoppedAt.current >= STOP_GUARD_MS) onSend(e.metaKey || e.ctrlKey);
  };
  return (
    <Tooltip content={`${label}${otherHint}`} shortcut={uploading || sending ? undefined : held ? `${mod} Enter` : "Enter"}>
      <button
        type="button" disabled={!canSend} onClick={click} aria-label={label}
        className={cn(
          "flex size-8 shrink-0 items-center justify-center rounded-full bg-accent text-[var(--text-on-accent)] transition hover:opacity-90 active:scale-[0.94]",
          "focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none disabled:cursor-default disabled:bg-hover-2 disabled:text-ink-3",
        )}
      >
        {sending ? <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" /> : <Icon className="h-4 w-4" aria-hidden="true" />}
      </button>
    </Tooltip>
  );
}
