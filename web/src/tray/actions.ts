import {
  addTodo, ApiError, fetchChatSession, fetchDomains, fetchOverview, fetchProposals, get, streamAskZeno, updateTodo,
} from "../api";
import { choiceAnswerText, latestQuestion, type ChoiceOption, type ChoiceSpec } from "../components/ask/choice";
import { buildRegistry, isSingleSpace } from "../domains";
import type { ActionProposal, ChatPermissionRequestEvent, DomainId, DomainScope, TodoConflictBody } from "../types";

export interface PendingPermission extends ChatPermissionRequestEvent { session_id: string; domain: DomainScope }

export const fetchPendingPermissions = (signal?: AbortSignal) =>
  get<{ ok: boolean; permissions: PendingPermission[] }>("/api/chat/permission/pending", undefined, undefined, signal);

/** What can be decided from the panel has to be readable there from the first to the last character. */
export function fitsWhole(text: string, maxChars = 320, maxLines = 8): boolean {
  return text.length <= maxChars && text.split("\n").length <= maxLines;
}

export async function fetchQuestions(chatId: string): Promise<ChoiceSpec[]> {
  const { session } = await fetchChatSession(chatId);
  return latestQuestion((session.messages ?? []).map((m, i) => ({ ...m, id: String(i) })))?.specs ?? [];
}

/** Sends the answer as the owner's message. The reply goes on in the background once the service has taken it. */
export async function answerQuestion(chatId: string, domain: DomainScope, spec: ChoiceSpec, option: ChoiceOption): Promise<void> {
  const request = new AbortController();
  let taken = false, refused = "";
  try {
    await streamAskZeno({ domain, session_id: chatId, message: choiceAnswerText([spec], [{ ids: [option.id], note: "" }]) }, (ev) => {
      if (ev.event === "error" && !taken) refused = ev.data.error;
      else taken = true;
      request.abort();
    }, request.signal);
  } catch (err) {
    if (!taken && !refused) throw err;
  }
  if (refused) throw new Error(refused);
}

export async function fetchTurn(domain: DomainId, proposalId: string): Promise<ActionProposal | null> {
  return (await fetchProposals({ domain, id: proposalId })).proposals[0] ?? null;
}

/** Sets `done` on the newest state of the to-do file; a change made elsewhere in between is no reason to refuse. */
export async function setTodoDone(domain: DomainId, id: string, done: boolean): Promise<void> {
  const version = (await fetchOverview(true)).todo_versions?.[domain] ?? "";
  try { await updateTodo({ domain, id, version, done }); } catch (err) {
    const newer = err instanceof ApiError && err.status === 409 ? (err.data as Partial<TodoConflictBody> | null)?.version : undefined;
    if (!newer) throw err;
    await updateTodo({ domain, id, version: newer, done });
  }
}

/** Adds a to-do to the default workspace; answers its name when there is more than one. */
export async function quickAdd(text: string): Promise<string | null> {
  const domains = buildRegistry(await fetchDomains());
  await addTodo({ domain: domains.defaultId, section: "triage", priority: "P1", text });
  return isSingleSpace(domains.list) ? null : domains.shortOf(domains.defaultId);
}
