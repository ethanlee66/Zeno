/** How Zeno puts an open to-do in its own words (`GET /api/todos/card`), read as the console does. */

import { parseOutboxDraft, type OutboxDraft } from "./drafts.ts";
import { list, obj, str } from "./model.ts";
import { dayOf, wall } from "./todoTime.ts";

export type CardReason = "not_a_todo" | "bad_actions" | "bad_reply" | "wrong_facts";
export const REASONS: CardReason[] = ["not_a_todo", "bad_actions", "bad_reply", "wrong_facts"];
export interface Feedback {
  vote: "up" | "down";
  reason: CardReason | null;
}
export interface TodoCard {
  lead: { sender: string; chatName: string; chatType: string; time: string; url: string };
  /** Goes on from the lead line. */
  body: string;
  actions: { id: string; text: string; used: boolean }[];
  draft: OutboxDraft | null;
  /** What the owner answered in the original chat; empty when nothing. */
  replied: string;
  feedback: Feedback | null;
}

function parseFeedback(raw: unknown): Feedback | null {
  const f = obj(raw);
  const vote = str(f.vote);
  if (vote !== "up" && vote !== "down") return null;
  return { vote, reason: REASONS.find((r) => r === f.reason) ?? null };
}

export function parseTodoCard(raw: unknown): TodoCard | null {
  const c = obj(raw);
  const lead = obj(c.lead);
  const body = str(c.body).trim();
  if (!body) return null;
  return {
    lead: {
      sender: str(lead.sender),
      chatName: str(lead.chat_name),
      chatType: str(lead.chat_type),
      time: str(lead.time),
      url: str(lead.chat_url),
    },
    body,
    actions: list(c.actions)
      .map(obj)
      .filter((a) => str(a.id) && str(a.text).trim())
      .map((a) => ({ id: str(a.id), text: str(a.text).trim(), used: Boolean(a.used_at) })),
    draft: parseOutboxDraft(c.draft),
    replied: str(obj(c.replied).text).trim(),
    feedback: parseFeedback(c.feedback),
  };
}

/** The clock as the message has it; the day only when it is not today, the year only when it is not this one. */
function leadTime(value: string, now: number): string {
  const at = wall(value);
  if (!at?.time) return "";
  const today = dayOf(new Date(now));
  if (at.day === today) return at.time;
  return `${at.day.slice(0, 4) === today.slice(0, 4) ? at.day.slice(5) : at.day} ${at.time}`;
}

export interface Lead {
  sender: string;
  when: string;
  /** Empty for a direct chat, which is named by its kind. */
  chat: string;
  direct: boolean;
  url: string | null;
}
export function cardLead({ lead }: Pick<TodoCard, "lead">, now: number): Lead {
  const direct = lead.chatType === "p2p";
  return {
    sender: lead.sender.trim().replace(/^@/, ""),
    when: leadTime(lead.time, now),
    chat: direct ? "" : lead.chatName.trim(),
    direct,
    url: lead.url.startsWith("https://") ? lead.url : null,
  };
}

/** Which optional parts have something to show. */
export const cardParts = (card: Pick<TodoCard, "actions" | "draft" | "replied">) => ({
  actions: card.actions.length > 0,
  reply: card.draft !== null && card.draft.status !== "discarded" && card.draft.text.trim() !== "",
  replied: card.replied !== "",
});
