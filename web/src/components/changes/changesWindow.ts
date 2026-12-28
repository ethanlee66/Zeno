import { scopeFields, type SessionScope } from "../../utils/sessionScope";

/** A session as `/changes.html` takes it. */
export const scopeQuery = (scope: SessionScope): string => new URLSearchParams(scopeFields(scope)).toString();

export function scopeFromQuery(query: string): SessionScope | null {
  const q = new URLSearchParams(query);
  const domain = q.get("domain"), todoId = q.get("todo_id"), proposalId = q.get("proposal_id");
  if (!domain) return null;
  if (todoId) return { domain, todoId };
  return proposalId ? { domain, proposalId } : null;
}

export function titleFromHash(hash: string): string {
  try { return decodeURIComponent(hash.slice(1)); } catch { return ""; }
}

/** Shows the changes of a session in their own window; there is one, and it moves on to the session asked for last. */
export async function openChangesWindow(scope: SessionScope, title: string): Promise<boolean> {
  const query = scopeQuery(scope);
  const openNative = window.zenoDesktop?.openChangesWindow;
  if (openNative) return openNative({ query, title }).then((res) => res.ok, () => false);
  // The title stays out of the request.
  const win = window.open(`/changes.html?${query}#${encodeURIComponent(title)}`, "zeno-changes", "popup,width=1280,height=840");
  win?.focus();
  return win !== null;
}
