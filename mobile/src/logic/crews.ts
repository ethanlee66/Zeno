/** Crews in the Ask Zeno tab: a lead's chat with the topics of its members. The rules are those of the console (`crewRows.ts`). */

import type { Topic } from "./chat.ts";
import { isUnderway, type Child } from "./children.ts";
import type { AskRoute } from "./topics.ts";

export interface MemberRow {
  id: string;
  name: string;
  logo: string;
  /** Its child topic, also while that is not in the list. Null: it has never worked. */
  childId: string | null;
  child: Child | null;
}
export interface CrewRow {
  id: string;
  name: string;
  logo: string;
  lead: Topic;
  members: MemberRow[];
  /** Other work the lead's topic handed out. */
  others: Child[];
}

/** By name, so that no row moves while one of them works. */
export function crewRows(topics: readonly Topic[]): CrewRow[] {
  return topics
    .flatMap((lead): CrewRow[] => {
      if (!lead.crew) return [];
      const { id, name, logo, members: known } = lead.crew;
      const members = known
        ? known.map(({ childId, ...m }): MemberRow => {
            const child =
              lead.children.find((c) => c.member?.id === m.id) ?? lead.children.find((c) => c.id === childId) ?? null;
            return { ...m, childId: child?.id ?? childId, child };
          })
        : lead.children.flatMap((c): MemberRow[] =>
            c.member ? [{ id: c.member.id, name: c.member.name, logo: "", childId: c.id, child: c }] : [],
          );
      const own = new Set(members.map((m) => m.childId));
      return [{ id, name, logo, lead, members, others: lead.children.filter((c) => !own.has(c.id)) }];
    })
    .sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
}

/** What asks for a look, the most urgent first. `result`: finished and not opened yet. */
const NEWS = ["needs_owner", "running", "failed", "result", "queued"] as const;
export type News = (typeof NEWS)[number];
const first = (news: readonly News[]): News | null => NEWS.find((n) => news.includes(n)) ?? null;

/** `text` replaces the name of the status. */
export interface MemberMark {
  status: News;
  text: string | null;
}
/** What a member is at; null while it has nothing to do. */
export function memberMark(child: Child | null): MemberMark | null {
  if (!child) return null;
  const text = child.member?.note ?? null;
  const { state } = child;
  if (isUnderway(state)) return { status: state === "running" || state === "sending" ? "running" : "queued", text };
  if (child.member?.failed || state === "failed") return { status: "failed", text };
  if (state === "needs_owner") return { status: "needs_owner", text };
  return state === "completed" && child.unseen ? { status: "result", text } : null;
}

/** The member a folded crew speaks of. */
export function crewNews(row: CrewRow): { member: MemberRow; mark: MemberMark } | null {
  const marked = row.members.flatMap((member) => {
    const mark = memberMark(member.child);
    return mark ? [{ member, mark }] : [];
  });
  const status = first(marked.map((m) => m.mark.status));
  return marked.find((m) => m.mark.status === status) ?? null;
}

const newsOf = (c: Child): News[] => {
  if (c.state === "needs_owner") return ["needs_owner"];
  if (isUnderway(c.state)) return ["running"];
  if (!c.unseen) return [];
  return [c.state === "failed" || c.member?.failed ? "failed" : "result"];
};
/** The one thing that stands for all of them while they are not shown. A failure that was looked at is no news. */
export const childrenNews = (children: readonly Child[]): News | null => first(children.flatMap(newsOf));
export const topicsNews = (topics: readonly Topic[]): News | null =>
  first(
    topics.flatMap((x) => [
      ...(x.needsOwner ? (["needs_owner"] as const) : x.running ? (["running"] as const) : []),
      ...x.children.flatMap(newsOf),
    ]),
  );

/** The two lists of the tab. */
export type AskPart = "chats" | "bots";
/** The list that has what was opened last. */
export function partOf(topics: readonly Topic[] | null, opened: AskRoute | null): AskPart {
  const isIn = ({ id, children, crew }: Topic) =>
    opened?.kind === "chat"
      ? id === opened.id
      : children.some((c) => c.id === opened?.id) || crew?.members?.some((m) => m.childId === opened?.id);
  return opened && topics?.some((x) => x.crew && isIn(x)) ? "bots" : "chats";
}
