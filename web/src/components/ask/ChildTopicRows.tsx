import { useState } from "react";
import { ChevronDown, ChevronRight, ListTodo, ListX, Pencil } from "lucide-react";
import { useT } from "../../i18n";
import type { ChildView } from "../../types";
import { cn } from "../../utils/cn";
import { ContextMenu, Tooltip } from "../ui";
import { childrenSummary, childStatus, foldChildren } from "./childTopics";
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
        className={cn("inline-flex h-6 min-w-6 shrink-0 items-center justify-center gap-1 rounded-md px-1 text-stone-400 transition hover:bg-stone-200/60 hover:text-stone-800", FOCUS)}
      >
        {summary && <TopicDot status={summary} label={t.summary[summary]} />}
        <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", collapsed && "-rotate-90")} aria-hidden="true" />
      </button>
    </Tooltip>
  );
}

/** The child topics under their source topic, in dispatch order; finished and seen ones share one row that opens, unless `plain`. */
export function ChildTopicRows({ items, sourceTitle, openId, compact = false, plain = false, doneOpen, onToggleDone, onOpen, onRemove, onRename }: {
  items: ChildView[]; sourceTitle: string; openId?: string; compact?: boolean; plain?: boolean; doneOpen: boolean; onToggleDone: () => void;
  onOpen: (id: string) => void; onRemove: (id: string) => void; onRename: (id: string, title: string) => Promise<boolean>;
}) {
  const { topics: t, sessions: { menuOf } } = useT().ask;
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const { shown, folded } = plain ? { shown: items, folded: [] } : foldChildren(items, doneOpen ? undefined : openId);

  const row = (c: ChildView) => {
    if (renamingId === c.id) {
      return <li key={c.id}><RenameInput title={c.title} label={t.rename} onSave={(next) => onRename(c.id, next)} onClose={() => setRenamingId(null)} /></li>;
    }
    const status = childStatus(c), selected = c.id === openId;
    // The turning arc and the grey dot say enough on their own.
    const written = status !== "running" && status !== "done";
    const menu = [
      ...(c.kind === "session" ? [{ icon: Pencil, label: t.rename, takesFocus: true, onSelect: () => setRenamingId(c.id) }] : []),
      { icon: ListX, label: t.removeTip, onSelect: () => onRemove(c.id) },
    ];
    return (
      <ContextMenu key={c.id} items={menu} label={menuOf(c.title)}>
        <li
          className={cn(
            "flex items-center rounded-lg transition-colors",
            selected ? (compact ? "bg-pill text-stone-950" : "bg-white text-stone-950 shadow-pill-active") : "text-stone-600 hover:bg-pill/80 hover:text-stone-950 data-[state=open]:bg-pill/80",
          )}
        >
          <button
            type="button" aria-current={selected ? "page" : undefined} onClick={() => onOpen(c.id)}
            className={cn("flex h-7 min-w-0 flex-1 items-center gap-1.5 rounded-lg px-2 text-left", FOCUS)}
          >
            <span className="inline-flex w-3 shrink-0 items-center justify-center"><TopicDot status={status} label={written ? undefined : t.state[status]} /></span>
            <span className="min-w-0 flex-1 truncate text-sm" title={c.reason ? `${c.title}\n${c.reason}` : c.title}>{c.title}</span>
            {c.kind === "todo" && <ListTodo role="img" aria-label={t.todoMark} className="h-3.5 w-3.5 shrink-0 text-stone-400" />}
            {written && <TopicStateText status={status} />}
          </button>
        </li>
      </ContextMenu>
    );
  };

  return (
    <ul aria-label={t.childrenOf(sourceTitle)} className="my-0.5 ml-4 space-y-px border-l border-border-default pl-1.5">
      {shown.map(row)}
      {folded.length > 0 && (
        <li>
          <button
            type="button" aria-expanded={doneOpen} onClick={() => onToggleDone()}
            className={cn("flex h-7 w-full items-center gap-1.5 rounded-lg px-2 text-left text-xs text-stone-400 transition hover:bg-pill/80 hover:text-stone-700", FOCUS)}
          >
            <ChevronRight className={cn("h-3 w-3 shrink-0 transition-transform", doneOpen && "rotate-90")} aria-hidden="true" />
            {t.doneRow(folded.length)}
          </button>
        </li>
      )}
      {doneOpen && folded.map(row)}
    </ul>
  );
}
