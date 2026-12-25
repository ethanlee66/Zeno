import { useCallback, useRef, type RefObject } from "react";

/** Puts a picked answer into the message box: replaces the previous pick, keeps what the owner typed. A pick stands on
 *  its own line, so a sentence that merely ends with the same words is the owner's. */
export function draftWithReply(draft: string, reply: string, previousReply: string): string {
  if (previousReply && draft === previousReply) return reply;
  const hasPrevious = previousReply !== "" && draft.endsWith(`\n${previousReply}`);
  const typed = hasPrevious ? draft.slice(0, -previousReply.length) : draft;
  return typed.trim() ? `${typed.trimEnd()}\n${reply}` : reply;
}

type SetDraft = (update: (draft: string) => string) => void;

/** Handler for an answer picked on a shown page: it goes into the message box, the owner sends it. */
export function useReplyDraft(setDraft: SetDraft, inputRef: RefObject<HTMLTextAreaElement | null>): (reply: string) => void {
  const lastReplyRef = useRef("");
  return useCallback((reply: string) => {
    const previous = lastReplyRef.current;
    lastReplyRef.current = reply;
    setDraft((draft) => draftWithReply(draft, reply, previous));
    inputRef.current?.focus();
  }, [setDraft, inputRef]);
}
