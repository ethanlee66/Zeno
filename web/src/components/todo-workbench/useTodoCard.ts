import { useCallback, useReducer } from "react";
import { fetchTodoCard } from "../../api";
import type { DomainId, TodoCard } from "../../types";
import { reuseUnchanged } from "../../utils/polled";
import { usePolling } from "../../utils/usePolling";

/** Same pace as the overview. A card is written in the background, so it may turn up while the to-do is open. */
const POLL_MS = 30_000;
/** By to-do, so one that was open before shows its card at once; `null`: it has none. */
const CARDS = new Map<string, TodoCard | null>();

/**
 * The card of the open to-do; `undefined` until the server has answered. `possible`: only then it is asked for.
 * `stamp` changes when something about the to-do changed, which reads the card again.
 */
export function useTodoCard({ domain, todoId, possible, stamp }: { domain: DomainId; todoId: string; possible: boolean; stamp: string }) {
  const key = `${domain}:${todoId}`;
  const [, refresh] = useReducer((n: number) => n + 1, 0);

  const load = useCallback(async (signal?: AbortSignal) => {
    const known = CARDS.get(key);
    const next = await fetchTodoCard(domain, todoId, signal).then((res) => res.card ?? null, () => known ?? null);
    if (signal?.aborted) return;
    const card = reuseUnchanged(known, next);
    if (card === known) return;
    CARDS.set(key, card);
    refresh();
  }, [domain, key, todoId]);
  usePolling(load, possible ? POLL_MS : null, `${key}|${stamp}`);

  return { card: possible ? CARDS.get(key) : null, reload: load };
}
