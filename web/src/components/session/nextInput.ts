import type { SessionMessageItem, SessionNextInput } from "../../sessionDetailTypes";

const TICKS = "```";
const INFO = "zeno-next";

/** True when the last line may still grow into the opening fence of a `zeno-next` block. */
function isHalfFence(line: string, inCode: boolean): boolean {
  const t = line.trim();
  if (!t) return false;
  if (!t.startsWith(TICKS)) return TICKS.startsWith(t);
  const info = t.slice(TICKS.length).trim();
  // Bare ticks inside a code block are its closing fence.
  return info ? INFO.startsWith(info) : !inCode;
}

/**
 * Removes every `zeno-next` block from agent text, also one that is still streaming. Same rules as `extract` in
 * `backend/src/data/next_input.rs`; text without such a block is returned unchanged.
 */
export function stripNextInput(text: string): string {
  if (!text.includes("`")) return text;
  const lines = text.split("\n");
  const body: string[] = [];
  let inNext = false;
  let inCode = false;
  let removed = false;
  lines.forEach((line, i) => {
    const t = line.trim();
    const fence = t.startsWith(TICKS);
    if (inNext) {
      if (fence) inNext = false;
      return;
    }
    if (fence && t.slice(TICKS.length).trim() === INFO) {
      inNext = true;
      removed = true;
      return;
    }
    if (i === lines.length - 1 && isHalfFence(line, inCode)) {
      removed = true;
      return;
    }
    if (fence) inCode = !inCode;
    body.push(line);
  });
  return removed ? body.join("\n").trimEnd() : text;
}

/** The prediction of the session's last message; `null` once anything follows it. */
export function lastNextInput(messages: SessionMessageItem[]): SessionNextInput | null {
  const last = messages[messages.length - 1];
  return last?.role === "assistant" ? last.next ?? null : null;
}

export interface NextInputView { text: string; release: boolean }

/** The button above the composer; `hidden` while the session is busy or the owner has started an answer. */
export function nextInputView(next: SessionNextInput | null, hidden: boolean): NextInputView | null {
  if (!next?.text || hidden) return null;
  return { text: next.text, release: next.kind === "release" };
}
