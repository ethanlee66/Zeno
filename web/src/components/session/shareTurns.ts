import type { AskAttachment } from "../ask/chatAttachments";
import type { AskMessage } from "../ask/askModelHelpers";
import { thumbUrlOf } from "../todo-workbench/TodoAttachmentStrip";
import type { SessionTurnItem } from "./sessionTypes";

/** Names one message of a session: `partId` is set for those before a message that joined the running turn. */
export const messageRowId = (turnId: string, side: "ask" | "answer", partId = "") => `${turnId}:${partId}:${side}`;

/** The messages of one turn as the shared image draws them. A reply that is still being written is left out. */
export function shareMessagesOf(turnId: string, turn: SessionTurnItem, { running, error }: { running: boolean; error?: string }): AskMessage[] {
  const message = (side: "ask" | "answer", role: AskMessage["role"], content: string, partId?: string): AskMessage => (
    { id: messageRowId(turnId, side, partId), role, content, at: "", status: "done" }
  );
  const attachments = turn.previewItems.map((it): AskAttachment => {
    const url = thumbUrlOf(it);
    return { name: it.name, size: it.size, url: url ?? "", kind: url ? "image" : "file" };
  });

  const out: AskMessage[] = [];
  if (turn.userText || attachments.length) out.push({ ...message("ask", turn.saidBy === "event" ? "system_event" : "user", turn.userText), attachments });
  for (const part of turn.before) {
    if (part.text) out.push(message("answer", "assistant", part.text, part.id));
    out.push(message("ask", "user", part.said, part.id));
  }
  if (!running && (turn.assistantText || error)) {
    const reply = message("answer", "assistant", turn.assistantText);
    out.push(error ? { ...reply, status: "error", errorText: error } : reply);
  }
  return out;
}
