import type { RefObject } from "react";

/** Puts the caret behind the text of a message box, once the text set just now is in it. */
export const focusEnd = (box: RefObject<HTMLTextAreaElement | null>) => {
  requestAnimationFrame(() => {
    const el = box.current;
    el?.focus();
    el?.setSelectionRange(el.value.length, el.value.length);
  });
};
