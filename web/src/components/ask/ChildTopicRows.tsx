import { useState } from "react";
import { ChevronDown, ChevronRight, ListX, Pencil } from "lucide-react";
import { useT } from "../../i18n";
import type { ChildView } from "../../types";
import { cn } from "../../utils/cn";
import { Tooltip } from "../ui";
import { childrenSummary, childStatus, foldChildren } from "./childTopics";
import { RenameInput } from "./RenameInput";
import { TopicDot, TopicStateText } from "./TopicStatus";

const FOCUS = "focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none";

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

/** The child topics under their source topic, in dispatch order; finished and seen ones share one row that opens. */
export function ChildTopicRows({ items, sourceTitle, openId, compact = false, onOpen, onRemove, onRename }: {
  items: ChildView[]; sourceTitle: string; openId?: string; compact?: boolean;
  onOpen: (id: string) => void; onRemove: (id: string) => void; onRename: (id: string, title: string) => Promise<boolean>;
}) {
  const t = useT().ask.topics;
  const [doneOpen, setDoneOpen] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const { shown, folded } = foldChildren(items, openId);
  const actionCls = cn("flex size-6 items-center justify-center rounded-md text-stone-400 opacity-0 transition group-focus-within:opacity-100 group-hover:opacity-100 hover:bg-stone-200/60 hover:text-stone-800", FOCUS);

  const row = (c: ChildView) => {
    if (renamingId === c.id) {
      return <li key={c.id}><RenameInput title={c.title} label={t.renameTip} onSave={(next) => onRename(c.id, next)} onClose={() => setRenamingId(null)} /></li>;
    }
    const status = childStatus(c), selected = c.id === openId;
    return (
      <li
        key={c.id}
        className={cn(
          "group relative flex items-center rounded-lg transition-colors",
          selected ? (compact ? "bg-pill text-stone-950" : "bg-white text-stone-950 shadow-pill-active") : "text-stone-700 hover:bg-pill/80 hover:text-stone-950",
        )}
      >
        <button
          type="button" aria-current={selected ? "page" : undefined} onClick={() => onOpen(c.id)}
          className={cn("flex min-w-0 flex-1 items-center gap-1.5 rounded-lg px-2 py-1 text-left", FOCUS)}
        >
          <span className="inline-flex w-3 shrink-0 items-center justify-center"><TopicDot status={status} /></span>
          <span className="flex min-w-0 flex-1 flex-col">
            <span className="truncate text-sm" title={c.reason ? `${c.title}\n${c.reason}` : c.title}>{c.title}</span>
            <span className="flex items-center gap-1 text-xs text-stone-500">
              {c.kind === "todo" && <>{t.todoMark}<span aria-hidden="true">·</span></>}
              <TopicStateText status={status} />
            </span>
          </span>
        </button>
        <span className={cn("pointer-events-none absolute inset-y-0 right-1 flex items-center gap-0.5 rounded-lg pl-2 opacity-0 group-focus-within:pointer-events-auto group-focus-within:opacity-100 group-hover:pointer-events-auto group-hover:opacity-100", selected && !compact ? "bg-white" : "bg-pill")}>
          {c.kind === "session" && (
            <Tooltip content={t.renameTip}>
              <button type="button" onClick={() => setRenamingId(c.id)} aria-label={`${t.renameTip} · ${c.title}`} className={actionCls}><Pencil className="h-3.5 w-3.5" aria-hidden="true" /></button>
            </Tooltip>
          )}
          <Tooltip content={t.removeTip}>
            <button type="button" onClick={() => onRemove(c.id)} aria-label={`${t.removeTip} · ${c.title}`} className={actionCls}><ListX className="h-3.5 w-3.5" aria-hidden="true" /></button>
          </Tooltip>
        </span>
      </li>
    );
  };

  return (
    <ul aria-label={t.childrenOf(sourceTitle)} className="mt-0.5 ml-3.5 space-y-0.5 border-l border-border-subtle pl-1.5">
      {shown.map(row)}
      {folded.length > 0 && (
        <li>
          <button
            type="button" aria-expanded={doneOpen} onClick={() => setDoneOpen(!doneOpen)}
            className={cn("flex w-full items-center gap-1.5 rounded-lg px-2 py-1 text-left text-xs text-stone-400 transition hover:bg-pill/80 hover:text-stone-700", FOCUS)}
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
