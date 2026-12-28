import type { TodoCard } from "../types";

const pad = (n: number) => String(n).padStart(2, "0");
/** Clock time as the message has it, "12-24 14:29" when it is not from today, with the year when it is not this one. */
export function leadTime(time: string, now: Date): string {
  const m = /^(\d{4})-(\d{2}-\d{2})[T ](\d{2}:\d{2})/.exec(time.trim());
  if (!m) return "";
  const [, year, day, clock] = m;
  if (year !== String(now.getFullYear())) return `${year}-${day} ${clock}`;
  return day === `${pad(now.getMonth() + 1)}-${pad(now.getDate())}` ? clock : `${day} ${clock}`;
}

export interface CardLead {
  sender: string;
  when: string;
  /** The chat's own name; empty for a direct chat, which is named by its kind. */
  chat: string;
  direct: boolean;
  url: string | null;
}

export function cardLead({ lead }: Pick<TodoCard, "lead">, now: Date): CardLead {
  const direct = lead.chat_type === "p2p";
  return {
    sender: (lead.sender ?? "").trim().replace(/^@/, ""),
    when: leadTime(lead.time ?? "", now),
    chat: direct ? "" : (lead.chat_name ?? "").trim(),
    direct,
    url: lead.chat_url?.startsWith("https://") ? lead.chat_url : null,
  };
}

/** Which optional parts of the card have something to show. */
export function cardParts(card: Pick<TodoCard, "actions" | "draft" | "replied">): { actions: boolean; reply: boolean; replied: boolean } {
  return {
    actions: card.actions.some((a) => a.text.trim()),
    reply: Boolean(card.draft && card.draft.status !== "discarded" && card.draft.text.trim()),
    replied: Boolean(card.replied?.text.trim()),
  };
}

/** Where an action about code works: the repository and the short names of the files to start from. */
export function actionTarget({ repo, files }: Pick<TodoCard["actions"][number], "repo" | "files">): { repo: string; files: string[] } {
  const paths = (files ?? []).map((path) => path.split("/"));
  const sameName = (name: string | undefined) => paths.filter((p) => p.at(-1) === name).length > 1;
  return { repo: repo ?? "", files: paths.map((p) => p.slice(sameName(p.at(-1)) ? -2 : -1).join("/")) };
}

/** The to-do has a source message (`id:` is its own id), so it may have a card. */
export const mayHaveCard = (sourceIds: string[]): boolean => sourceIds.some((id) => !id.startsWith("id:"));
