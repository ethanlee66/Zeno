import { useState } from "react";
import { useT } from "../../i18n";
import type { ChildView } from "../../types";
import { childStatus } from "./childTopics";

/** Reads out child topics that changed state; the first list read is not news. */
export function TopicAnnouncer({ items }: { items: ChildView[] }) {
  const t = useT().ask.topics;
  const [known, setKnown] = useState<{ items: ChildView[]; states: Map<string, string> } | null>(null);
  const [message, setMessage] = useState("");
  if (known?.items !== items) {
    const changed = items.filter((c) => { const was = known?.states.get(c.id); return was !== undefined && was !== c.state; });
    setKnown({ items, states: new Map(items.map((c) => [c.id, c.state])) });
    if (changed.length) setMessage(changed.map((c) => t.announce(c.title, t.state[childStatus(c)])).join("; "));
  }
  return <p role="status" className="sr-only">{message}</p>;
}
