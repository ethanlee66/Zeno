import type { RefObject } from "react";
import { isImeComposing, useWindowKeydown } from "../../utils/shortcuts";
import { overlayAbove } from "../voice/dictationShortcut";

/** Esc for `ref` while it is on screen with no menu or dialog above it. Runs before every other Escape: closing the drawer,
 *  leaving the to-do or the input. */
export function useOwnEscape(ref: RefObject<HTMLElement | null>, onEscape: () => void): void {
  useWindowKeydown((e) => {
    const el = ref.current;
    if (e.key !== "Escape" || isImeComposing(e) || !el?.getClientRects().length || overlayAbove(el)) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    onEscape();
  }, true);
}
