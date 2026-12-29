import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { ActionProposal } from "../../types";
import type { ToastFn } from "../../utils/useTodoActions";
import type { AskMessage } from "../ask/askModelHelpers";
import { useShareSelection, withQuestion, type ShareSelection } from "../ask/useShareSelection";

/** What the rows of a session need; the same object until the selection changes. */
export interface ShareRows {
  selected: ReadonlySet<string> | null;
  /** The messages that can be picked. */
  offered: ReadonlySet<string>;
  start: (id: string) => void;
  toggle: (id: string) => void;
}

export interface SessionShare {
  selection: ShareSelection;
  rows: ShareRows;
  /** Each session of the thread says how to read its messages, after every change of them. */
  offer: (proposalId: string, read: () => AskMessage[]) => void;
  withdraw: (proposalId: string) => void;
}

const NO_MESSAGES: AskMessage[] = [];
const NO_DOMAIN = () => undefined;

const isSame = (a: AskMessage, b: AskMessage | undefined) => a.id === b?.id && a.content === b.content && a.errorText === b.errorText;

/** Shares messages of an agent session as an image. While messages are picked they follow the thread, so the image shows what is on screen. */
export function useSessionShare({ proposals, resetKey, onToast }: { proposals: ActionProposal[]; resetKey: string; onToast?: ToastFn }): SessionShare {
  const [messages, setMessages] = useState(NO_MESSAGES);
  const selection = useShareSelection({ messages, resetKey, domainShort: NO_DOMAIN, onToast });
  const { selected, toggle, start: select, cancel } = selection;

  const sources = useRef(new Map<string, () => AskMessage[]>());
  const latest = useRef({ proposals, messages, selected });
  useLayoutEffect(() => { latest.current = { proposals, messages, selected }; });
  const readAll = useCallback(() => latest.current.proposals.flatMap((p) => sources.current.get(p.id)?.() ?? []), []);

  const start = useCallback((id: string) => {
    const all = readAll();
    setMessages(all);
    select(withQuestion(all, id, (m) => m.role !== "assistant"));
  }, [readAll, select]);

  const offer = useCallback<SessionShare["offer"]>((proposalId, read) => {
    sources.current.set(proposalId, read);
    const { messages: shown, selected: picked } = latest.current;
    if (!picked) return;
    const now = readAll();
    const ids = new Set(now.map((m) => m.id));
    // A picked message was taken back, e.g. its turn is being replaced from the phone.
    if ([...picked].some((id) => !ids.has(id))) cancel();
    else if (now.length !== shown.length || !now.every((m, i) => isSame(m, shown[i]))) setMessages(now);
  }, [cancel, readAll]);
  const withdraw = useCallback((proposalId: string) => { sources.current.delete(proposalId); }, []);

  const rows = useMemo<ShareRows>(() => ({ selected, offered: new Set(messages.map((m) => m.id)), start, toggle }), [messages, selected, start, toggle]);
  return { selection, rows, offer, withdraw };
}
