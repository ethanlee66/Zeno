import { useCallback, useReducer, useRef } from "react";
import { fetchTodoCard, sendTodoCardFeedback } from "../../api";
import { tr } from "../../i18n";
import type { DomainId, TodoCard, TodoCardReason, TodoCardVote } from "../../types";
import { errMsg } from "../../utils/common";
import { reuseUnchanged } from "../../utils/polled";
import { usePolling } from "../../utils/usePolling";
import type { ToastFn } from "../../utils/useTodoActions";

/** Same pace as the overview. A card is written in the background, so it may turn up while the to-do is open. */
const POLL_MS = 30_000;
/** By to-do, so one that was open before shows its card at once; `null`: it has none. */
const CARDS = new Map<string, TodoCard | null>();

/**
 * The card of the open to-do; `undefined` until the server has answered. `possible`: only then it is asked for.
 * `stamp` changes when something about the to-do changed, which reads the card again.
 */
export function useTodoCard({ domain, todoId, possible, stamp, onToast }: {
  domain: DomainId; todoId: string; possible: boolean; stamp: string; onToast: ToastFn;
}) {
  const key = `${domain}:${todoId}`;
  const [, refresh] = useReducer((n: number) => n + 1, 0);
  /** Counts local writes: an answer asked for before one of them is outdated. */
  const writesRef = useRef(0);

  const load = useCallback(async (signal?: AbortSignal) => {
    const writes = writesRef.current;
    const known = CARDS.get(key);
    const next = await fetchTodoCard(domain, todoId, signal).then((res) => res.card ?? null, () => known ?? null);
    if (signal?.aborted || writesRef.current !== writes) return;
    const card = reuseUnchanged(known, next);
    if (card === known) return;
    CARDS.set(key, card);
    refresh();
  }, [domain, key, todoId]);
  usePolling(load, possible ? POLL_MS : null, `${key}|${stamp}`);

  const vote = useCallback(async (next: TodoCardVote | null, reason?: TodoCardReason) => {
    const card = CARDS.get(key);
    if (!card) return;
    writesRef.current += 1;
    CARDS.set(key, { ...card, feedback: next && { vote: next, reason, at: new Date().toISOString() } });
    refresh();
    try {
      await sendTodoCardFeedback({ domain, todo_id: todoId, vote: next, ...(reason ? { reason } : {}) });
    } catch (err) {
      onToast(errMsg(err, tr().todos.card.voteFailed), { tone: "error" });
      CARDS.set(key, card);
      refresh();
    }
    writesRef.current += 1;
    void load();
  }, [domain, key, load, onToast, todoId]);

  return { card: possible ? CARDS.get(key) : null, reload: load, vote };
}
