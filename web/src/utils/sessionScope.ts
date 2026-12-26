import type { DomainId } from "../types";

/** What an agent session belongs to: a to-do, or (a child topic without one) the session record itself. */
export type SessionScope =
  | { domain: DomainId; todoId: string; proposalId?: undefined }
  | { domain: DomainId; proposalId: string; todoId?: undefined };

/** The scope as the session endpoints take it: `todo_id` or `proposal_id`, never both. */
export const scopeFields = (scope: SessionScope): { domain: DomainId; todo_id: string } | { domain: DomainId; proposal_id: string } =>
  (scope.todoId !== undefined ? { domain: scope.domain, todo_id: scope.todoId } : { domain: scope.domain, proposal_id: scope.proposalId });

export const scopeKey = (scope: SessionScope): string =>
  (scope.todoId !== undefined ? `${scope.domain}::${scope.todoId}` : `${scope.domain}::session:${scope.proposalId}`);
