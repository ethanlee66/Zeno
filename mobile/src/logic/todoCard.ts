/** How Zeno puts an open to-do in its own words (`GET /api/todos/card`), read as the console does. */

import { parseOutboxDraft, type OutboxDraft } from "./drafts.ts";
import { list, obj, str } from "./model.ts";
import { dayOf, wall } from "./todoTime.ts";

export interface CardAction {
  id: string;
  /** The short label. */
  text: string;
  /** The complete instruction that a tap sends. */
  prompt: string;
  /** Empty when it is not about code. */
  repo: string;
  /** Paths inside the repository. */
  files: string[];
  used: boolean;
}
export interface TodoCard {
  lead: { sender: string; chatName: string; chatType: string; time: string; url: string };
  body: string;
  actions: CardAction[];
  draft: OutboxDraft | null;
  /** What the owner answered in the original chat; empty when nothing. */
  replied: string;
  /** When the card was written; empty when unknown. */
  writtenAt: string;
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
      .map((a) => ({
        id: str(a.id),
        text: str(a.text).trim(),
        prompt: str(a.prompt).trim(),
        repo: str(a.repo),
        files: list(a.files).map(str).filter(Boolean),
        used: Boolean(a.used_at),
      })),
    draft: parseOutboxDraft(c.draft),
    replied: str(obj(c.replied).text).trim(),
    writtenAt: str(c.written_at),
  };
}

/** The clock as it was written; the day only when it is not today, the year only when it is not this one. */
export function cardTime(value: string, now: number): string {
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
    when: cardTime(lead.time, now),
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

/** Where an action about code works: the repository and the short names of the files to start from. */
export function actionTarget({ repo, files }: Pick<CardAction, "repo" | "files">): { repo: string; files: string[] } {
  const paths = files.map((path) => path.split("/"));
  const sameName = (name: string | undefined) => paths.filter((p) => p.at(-1) === name).length > 1;
  return { repo, files: paths.map((p) => p.slice(sameName(p.at(-1)) ? -2 : -1).join("/")) };
}
