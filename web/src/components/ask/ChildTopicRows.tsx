import { useState } from "react";
import { ChevronDown, ListTodo, ListX, Pencil } from "lucide-react";
import { useT } from "../../i18n";
import type { ChildView } from "../../types";
import { cn } from "../../utils/cn";
import { ContextMenu, Tooltip } from "../ui";
import { childrenSummary, childStatus } from "./childTopics";
import { RenameInput } from "./RenameInput";
import { TopicDot, TopicStateText } from "./TopicStatus";

export const FOCUS = "focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none";

/** Folds a source topic's children away; while folded, one dot stands for all of them. */
export function ChildrenToggle({ items, collapsed, onToggle }: { items: ChildView[]; collapsed: boolean; onToggle: () => void }) {
  const t = useT().ask.topics;
  const summary = collapsed ? childrenSummary(items) : null;
  const label = collapsed ? t.showChildren(items.length) : t.hideChildren;
  return (
    <Tooltip content={summary ? `${label} · ${t.summary[summary]}` : label}>
      <button
        type="button" aria-expanded={!collapsed} aria-label={label} onClick={onToggle}
        className={cn("inline-flex h-6 min-w-6 shrink-0 items-center justify-end gap-1 rounded-md px-1.25 text-stone-400 transition hover:bg-stone-200/60 hover:text-stone-800", FOCUS)}
      >
        {summary && <TopicDot status={summary} label={t.summary[summary]} />}
        <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", collapsed && "-rotate-90")} aria-hidden="true" />
      </button>
    </Tooltip>
  );
}

/** One branch of the tree: a rounded elbow to the row, and the trunk running on to the next one. */
const BRANCH = cn(
  "relative pl-2.5 before:absolute before:-top-0.5 before:bottom-1/2 before:left-0 before:w-2.5 before:rounded-bl-lg before:border-b before:border-l before:border-border-strong",
  "not-last:after:absolute not-last:after:inset-y-0 not-last:after:left-0 not-last:after:border-l not-last:after:border-border-strong",
);

/** The child topics under their source topic, in dispatch order. */
export function ChildTopicRows({ items, sourceTitle, openId, compact = false, onOpen, onRemove, onRename }: {
  items: ChildView[]; sourceTitle: string; openId?: string; compact?: boolean;
  onOpen: (id: string) => void; onRemove: (id: string) => void; onRename: (id: string, title: string) => Promise<boolean>;
}) {
  const { topics: t, sessions: { menuOf } } = useT().ask;
  const [renamingId, setRenamingId] = useState<string | null>(null);

  const row = (c: ChildView) => {
    if (renamingId === c.id) {
      return <li key={c.id} className={BRANCH}><RenameInput title={c.title} label={t.rename} onSave={(next) => onRename(c.id, next)} onClose={() => setRenamingId(null)} /></li>;
    }
    const status = childStatus(c), selected = c.id === openId;
    // The turning arc and the grey dot say enough on their own.
    const written = status !== "running" && status !== "done";
    const menu = [
      ...(c.kind === "session" ? [{ icon: Pencil, label: t.rename, takesFocus: true, onSelect: () => setRenamingId(c.id) }] : []),
      { icon: ListX, label: t.removeTip, onSelect: () => onRemove(c.id) },
    ];
    return (
      <li key={c.id} className={BRANCH}>
        <ContextMenu items={menu} label={menuOf(c.title)}>
          <div
            className={cn(
              "flex items-center rounded-lg transition-colors",
              selected ? (compact ? "bg-pill text-stone-950" : "bg-white text-stone-950 shadow-pill-active") : "text-stone-600 hover:bg-pill/80 hover:text-stone-950 data-[state=open]:bg-pill/80",
            )}
          >
            <button
              type="button" aria-current={selected ? "page" : undefined} onClick={() => onOpen(c.id)}
              className={cn("flex h-7 min-w-0 flex-1 items-center gap-1.5 rounded-lg pr-2 pl-1.5 text-left", FOCUS)}
            >
              <span className="inline-flex w-3 shrink-0 items-center justify-center"><TopicDot status={status} label={written ? undefined : t.state[status]} /></span>
              <span className="min-w-0 flex-1 truncate text-sm" title={c.reason ? `${c.title}\n${c.reason}` : c.title}>{c.title}</span>
              {c.kind === "todo" && <ListTodo role="img" aria-label={t.todoMark} className="h-3.5 w-3.5 shrink-0 text-stone-400" />}
              {written && <TopicStateText status={status} />}
            </button>
          </div>
        </ContextMenu>
      </li>
    );
  };

  return (
    <ul aria-label={t.childrenOf(sourceTitle)} className="mt-0.5 mb-1 ml-4 space-y-px">
      {items.map(row)}
    </ul>
  );
}
