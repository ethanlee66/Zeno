import { useEffect, useRef, useState } from "react";
import { keptShown, nextShown } from "./logic/reveal.ts";
import { isReduced } from "./motion";

/** Reading does not get smoother from more than this. */
const EVERY_MS = 30;

/** The part of a growing text to show now. What was there from the start is there at once. */
export function useReveal(text: string, growing: boolean): { text: string; done: boolean } {
  const [shown, setShown] = useState(text.length);
  const now = useRef({ text, shown: text.length, at: 0 });
  const kept = keptShown(now.current.text, text, now.current.shown);
  const at = isReduced() ? text.length : Math.min(kept, text.length);
  useEffect(() => {
    now.current = { ...now.current, text, shown: at };
    if (at >= text.length) {
      setShown(at);
      return;
    }
    let frame = requestAnimationFrame(function step() {
      const time = performance.now();
      // Kept across texts: pieces may arrive faster than they are shown.
      const passed = time - now.current.at;
      if (passed >= EVERY_MS) {
        const next = nextShown(text, now.current.shown, Math.min(passed, EVERY_MS * 2));
        now.current = { text, shown: next, at: time };
        setShown(next);
        if (next >= text.length) return;
      }
      frame = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(frame);
    // `at` is where it stood when the text changed.
  }, [text]);
  const end = Math.max(at, Math.min(shown, text.length));
  return { text: text.slice(0, end), done: !growing && end >= text.length };
}
