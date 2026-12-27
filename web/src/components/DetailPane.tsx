import type { ReactNode, RefObject } from "react";
import { ChevronDown, ChevronUp, ListChecks, X } from "lucide-react";
import type { OpenMessageFn } from "../domains";
import type { DomainId, DomainScope, OverviewResponse, TodoItem } from "../types";
import { useT } from "../i18n";
import type { Segment, TodoEntity } from "../utils/cockpit";
import type { ToastFn } from "../utils/useTodoActions";
import { MessageContext } from "./MessageContext";
import type { AgentSessionHandle } from "./session";
import type { TodoDraftSectionHandle } from "./todo-workbench/TodoDraftSection";
import { TodoWorkbenchPane } from "./todo-workbench/TodoWorkbenchPane";
import { Button, Tooltip } from "./ui";

export interface AskZenoLaunch { domain: DomainScope; todoId?: string; title?: string; initialPrompt?: string; }

export interface DetailPaneProps {
  entity: TodoEntity | null;
  data: OverviewResponse;
  detailRef: RefObject<HTMLDivElement | null>;
  composerRef?: RefObject<AgentSessionHandle | null>;
  draftRef?: RefObject<TodoDraftSectionHandle | null>;
  segment?: Segment;
  busyTodo?: boolean;
  canStepPrev?: boolean;
  canStepNext?: boolean;
  onStepSelect?: (dir: -1 | 1) => void;
  onToggleTodo?: (t: TodoItem) => void;
  onSnoozeTodo?: (t: TodoItem, snooze: string | null) => void;
  onDueTodo?: (t: TodoItem, due: string | null) => void;
  onOpenMessage: OpenMessageFn;
  onChanged?: () => void;
  onToast: ToastFn;
  onClose?: () => void;
}

export function DetailTopBar({
  canStepPrev,
  canStepNext,
  onStepSelect,
  actions,
  onClose,
}: {
  canStepPrev?: boolean;
  canStepNext?: boolean;
  onStepSelect?: (dir: -1 | 1) => void;
  actions?: ReactNode;
  onClose?: () => void;
}) {
  const td = useT().todos.detail;
  return (
    <div className="shrink-0 border-b border-border-subtle bg-white px-5 py-2.5 sm:px-8">
      <div className="mx-auto flex min-h-7 max-w-[680px] flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1">
          {onStepSelect && (
            <>
              <Tooltip content={td.prevItem} shortcut="↑">
                <Button variant="ghost" size="icon-sm" disabled={!canStepPrev} onClick={() => onStepSelect(-1)} aria-label={td.prevItem} className="text-stone-500 hover:text-stone-900">
                  <ChevronUp className="h-3.5 w-3.5" />
                </Button>
              </Tooltip>
              <Tooltip content={td.nextItem} shortcut="↓">
                <Button variant="ghost" size="icon-sm" disabled={!canStepNext} onClick={() => onStepSelect(1)} aria-label={td.nextItem} className="text-stone-500 hover:text-stone-900">
                  <ChevronDown className="h-3.5 w-3.5" />
                </Button>
              </Tooltip>
            </>
          )}
        </div>

        <div className="flex min-w-0 flex-wrap items-center justify-end gap-1">
          {actions}
          {onClose && (
            <Tooltip content={td.close} shortcut="Esc">
              <Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={td.closeAria}>
                <X className="h-4 w-4" />
              </Button>
            </Tooltip>
          )}
        </div>
      </div>
    </div>
  );
}

export function SourceEvidence({ domain, sourceIds, cleanSources = [] }: {
  domain: DomainId | null; sourceIds: string[]; cleanSources?: string[];
}) {
  const td = useT().todos.detail;
  // `id:<slug>` is the to-do's own id, not a message.
  const id = sourceIds.find((x) => !x.startsWith("id:"));
  if (domain && id) {
    return (
      <MessageContext
        key={`${domain}|${id}`}
        domain={domain}
        id={id}
        before={0}
        after={0}
      />
    );
  }
  if (id) return <p className="text-xs text-stone-400">{td.noDomain}</p>;
  return cleanSources.length > 0 ? (
    <p className="border-t border-stone-100 pt-3 text-xs leading-relaxed text-stone-400">
      <span className="font-medium text-stone-500">{td.source}</span>
      {cleanSources.join(" · ")}
    </p>
  ) : null;
}

export function DetailPane(p: DetailPaneProps) {
  const td = useT().todos.detail;
  if (!p.entity) {
    return (
      <>
        {p.onClose && (
          <div className="flex shrink-0 justify-end px-4 pt-2.5">
            <Tooltip content={td.close} shortcut="Esc">
              <Button variant="ghost" size="icon-sm" onClick={p.onClose} aria-label={td.closeAria}>
                <X className="h-4 w-4" />
              </Button>
            </Tooltip>
          </div>
        )}
        <div ref={p.detailRef} tabIndex={-1} className="relative min-h-0 flex-1 overflow-y-auto px-6 py-6 focus-visible:outline-none sm:px-8 sm:py-7">
          <div className="mx-auto flex max-w-[680px] flex-col items-center justify-center gap-2 py-24 text-center">
            <ListChecks className="h-5 w-5 text-stone-300" />
            <p className="text-xs text-stone-400">{td.emptySelection}</p>
          </div>
        </div>
      </>
    );
  }

  return (
    <TodoWorkbenchPane
      entity={p.entity}
      data={p.data}
      detailRef={p.detailRef}
      composerRef={p.composerRef}
      draftRef={p.draftRef}
      segment={p.segment}
      busyTodo={p.busyTodo}
      canStepPrev={p.canStepPrev}
      canStepNext={p.canStepNext}
      onStepSelect={p.onStepSelect}
      onToggleTodo={p.onToggleTodo}
      onSnoozeTodo={p.onSnoozeTodo}
      onDueTodo={p.onDueTodo}
      onOpenMessage={p.onOpenMessage}
      onChanged={p.onChanged}
      onToast={p.onToast}
      onClose={p.onClose}
    />
  );
}
