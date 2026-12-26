import type { ActionProposal, DomainId, ProposalStatus, SpawnItem, SpawnState } from "../../types";
import { stripMarkdownToPlain } from "../../utils/richText";
import type { AskMessage } from "./askModelHelpers";
import type { TopicStatus } from "./childTopics";
import { dispatchStatus } from "./childTopics";

/** One task of an old message (card, task-group member or sub-agent); read-only. */
export interface LegacyRow { id: string; domain: DomainId; title: string; status: TopicStatus | null; }

const CARD_STATE: Record<Exclude<ProposalStatus, "executed">, SpawnState> = {
  pending_approval: "expired", expired: "expired", rejected: "expired", executing: "running", failed: "failed",
};

function cardStatus(p: ActionProposal): TopicStatus {
  if (p.status !== "executed") return dispatchStatus(CARD_STATE[p.status]);
  if (p.session_active) return "running";
  const end = p.receipt?.session_status?.toLowerCase() ?? "";
  if (end === "failed" || end === "error") return "failed";
  return end === "cancelled" || end === "canceled" || end === "aborted" ? "stopped" : "done";
}

const cardRow = (p: ActionProposal): LegacyRow => {
  const title = p.receipt?.title || p.payload?.title || p.id;
  return { id: p.id, domain: p.domain, title: stripMarkdownToPlain(title) || title, status: cardStatus(p) };
};

export const isDispatchItem = (s: SpawnItem): s is SpawnItem & { dispatch_id: string; child_id: string } => Boolean(s.dispatch_id && s.child_id);

/** Rows of a message written before dispatches existed: cards, then group members, then sub-agents, each once. */
export function legacyRows(m: Pick<AskMessage, "proposals" | "taskGroups" | "spawns">): LegacyRow[] {
  const rows = new Map<string, LegacyRow>();
  const add = (row: LegacyRow) => { if (!rows.has(row.id)) rows.set(row.id, row); };
  for (const p of m.proposals ?? []) add(cardRow(p));
  for (const g of m.taskGroups ?? []) for (const p of [...(g.children ?? []), ...(g.review ? [g.review] : [])]) add(cardRow(p));
  for (const s of m.spawns ?? []) {
    if (!isDispatchItem(s) && s.proposal_id) add({ id: s.proposal_id, domain: s.domain, title: s.title, status: s.state ? dispatchStatus(s.state) : null });
  }
  return [...rows.values()];
}
