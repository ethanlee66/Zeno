import { useCallback, useMemo, useRef, useState } from "react";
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
  /** Reads the messages of each session of the thread, by proposal id; filled in by the thread. */
  sources: Map<string, () => AskMessage[]>;
}

const NO_MESSAGES: AskMessage[] = [];
const NO_DOMAIN = () => undefined;

/** Shares messages of an agent session as an image. The messages are read once, when the selection starts, so a running turn does not disturb it. */
export function useSessionShare({ proposals, resetKey, onToast }: { proposals: ActionProposal[]; resetKey: string; onToast?: ToastFn }): SessionShare {
  const sources = useMemo<SessionShare["sources"]>(() => new Map(), [resetKey]);
  const [messages, setMessages] = useState(NO_MESSAGES);
  const selection = useShareSelection({ messages, resetKey, domainShort: NO_DOMAIN, onToast });

  const latest = useRef({ proposals, sources });
  latest.current = { proposals, sources };
  const { selected, toggle, start: select } = selection;
  const start = useCallback((id: string) => {
    const all = latest.current.proposals.flatMap((p) => latest.current.sources.get(p.id)?.() ?? []);
    setMessages(all);
    select(withQuestion(all, id, (m) => m.role !== "assistant"));
  }, [select]);

  const rows = useMemo<ShareRows>(() => ({ selected, offered: new Set(messages.map((m) => m.id)), start, toggle }), [messages, selected, start, toggle]);
  return { selection, rows, sources };
}
