import { isMacPlatform, OVERLAY_SELECTOR } from "../../utils/shortcuts";
import { createDictationKeys, type DictationActions } from "./dictationKeys";
import { getVoiceState, isDictationOffered } from "./voiceStore";

export const dictationShortcutHint = () => (isMacPlatform(window.zenoDesktop?.platform) ? "⌘⇧D" : "Ctrl+Shift+D");

/** Open layers other than the dialog that holds the composer; tooltips, closed, still mounted dialogs and what a dialog
 *  above has made inert (`aria-hidden`) don't count. */
export function overlayAbove(composer: HTMLElement): boolean {
  return [...document.querySelectorAll(OVERLAY_SELECTOR)].some(
    (el) => !el.contains(composer) && !el.querySelector('[role="tooltip"]') && !el.closest('[aria-hidden="true"]') && el.getClientRects().length > 0,
  );
}

export function bindDictationKeys(composer: HTMLElement, actions: DictationActions): () => void {
  const keys = createDictationKeys({
    ...actions,
    // Without dictation, or while the composer is hidden, the keys are left to others.
    blocked: () => (actions.phase() === "idle" && !isDictationOffered(getVoiceState().status))
      || composer.getClientRects().length === 0 || overlayAbove(composer),
    now: () => performance.now(),
  });
  const onKeyDown = (e: KeyboardEvent) => {
    if (!keys.keydown(e)) return;
    e.preventDefault();
    e.stopImmediatePropagation();
  };
  // Capture on window runs before the drawer's own Escape listener on document.
  window.addEventListener("keydown", onKeyDown, true);
  window.addEventListener("keyup", keys.keyup, true);
  window.addEventListener("blur", keys.blur);
  return () => {
    window.removeEventListener("keydown", onKeyDown, true);
    window.removeEventListener("keyup", keys.keyup, true);
    window.removeEventListener("blur", keys.blur);
  };
}
