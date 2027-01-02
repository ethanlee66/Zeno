import type { ChatSessionSummary } from "../../types";
import { allChildren, childrenSummary } from "./childTopics";

/** The two lists of Ask Zeno: ordinary chats, and the crews. */
export type ListTab = "chats" | "bots";
/** What covers the chat: a child topic by its id, or the page of a member that has none yet. */
type Covering = { kind: "child"; id: string } | { kind: "member" } | { kind: "old" } | null;

const ofCrew = (s: ChatSessionSummary): boolean => Boolean(s.crew);

/** The list that holds what is open. `activeId`: null for a new chat. */
export function tabOf(sessions: ChatSessionSummary[], activeId: string | null, covering: Covering): ListTab {
  if (covering?.kind === "member") return "bots";
  if (covering?.kind === "old") return "chats";
  const open = sessions.find((s) => (covering ? s.children?.some((c) => c.id === covering.id) : s.id === activeId));
  return open && ofCrew(open) ? "bots" : "chats";
}

export type TabNews = NonNullable<ReturnType<typeof childrenSummary>>;
const NEWS: TabNews[] = ["needs_owner", "running", "failed", "result"];

/** The one thing each list asks a look for, the most urgent first. */
export function tabNews(sessions: ChatSessionSummary[], unreadIds: ReadonlySet<string>): Record<ListTab, TabNews | null> {
  const newsOf = (list: ChatSessionSummary[]): TabNews | null => {
    const found = new Set([
      childrenSummary(allChildren(list)),
      ...list.map((s) => (s.pending_permission ? "needs_owner" : s.running ? "running" : unreadIds.has(s.id) ? "result" : null)),
    ]);
    return NEWS.find((n) => found.has(n)) ?? null;
  };
  return { chats: newsOf(sessions.filter((s) => !ofCrew(s))), bots: newsOf(sessions.filter(ofCrew)) };
}
