import { isImeComposing, isModShift } from "../../utils/shortcuts";
import type { VoiceRecordPhase } from "./dictation";

const HOLD_MS = 300;

export interface DictationActions {
  phase: () => VoiceRecordPhase;
  start: () => void;
  stop: () => void;
  cancel: () => void;
}

/** Decides what the dictation keys do: hold to talk, tap to toggle, Escape to cancel. `keydown` returns true when the key is used up. */
export function createDictationKeys({ phase, start, stop, cancel, blocked, now }: DictationActions & {
  /** Another dialog or popover lies over the composer, or there is no dictation here. */
  blocked: () => boolean;
  now: () => number;
}) {
  let heldSince: number | null = null;
  let escapeUsed = false;

  function release() {
    const since = heldSince;
    heldSince = null;
    if (since !== null && now() - since >= HOLD_MS) stop();
  }

  return {
    keydown(e: KeyboardEvent): boolean {
      if (e.key === "Escape") {
        // Repeats of the Escape that cancelled must not go on to close the drawer.
        if (e.repeat && escapeUsed) return true;
        escapeUsed = false;
        if (isImeComposing(e) || phase() === "idle" || blocked()) return false;
        escapeUsed = true;
        heldSince = null;
        cancel();
        return true;
      }
      if (e.code !== "KeyD" || !isModShift(e)) return false;
      if (e.repeat) return heldSince !== null || !blocked();
      if (blocked()) return false;
      heldSince = null;
      const current = phase();
      if (current === "idle") {
        heldSince = now();
        start();
      } else if (current !== "transcribing" && current !== "failed") stop();
      return true;
    },
    keyup(e: KeyboardEvent) {
      // macOS may omit the letter's keyup while Command is held, so letting go of a modifier ends the hold too.
      if (e.code === "KeyD" || !e.shiftKey || !(e.metaKey || e.ctrlKey)) release();
    },
    blur: release,
  };
}
