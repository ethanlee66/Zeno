import type { ReactNode, RefObject } from "react";
import { ChevronDown, ChevronUp, ListChecks, X } from "lucide-react";
import { DOM_CLS, domainBadgeInfo, domStyle, type OpenMessageFn } from "../domains";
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
export type QueueEntity = TodoEntity;

export interface DetailPaneProps {
  entity: TodoEntity | null;
  now: Date;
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
  onToast?: ToastFn;
  onClose?: () => void;
}

const prioPillCls = (p: string) =>
  p === "P0" ? "border border-rose-200/80 bg-rose-50 text-rose-700"
    : p === "P1" ? "border border-amber-200/70 bg-amber-50 text-amber-800"
    : "bg-stone-100 text-stone-600";

export function DetailTopBar({
  dInfo,
  priority,
  statusText,
  statusBadgeCls,
  extraBadges,
  canStepPrev,
  canStepNext,
  onStepSelect,
  actions,
  onClose,
}: {
  dInfo: ReturnType<typeof domainBadgeInfo>;
  priority: string;
  statusText: string;
  statusBadgeCls: string;
  extraBadges?: ReactNode;
  canStepPrev?: boolean;
  canStepNext?: boolean;
  onStepSelect?: (dir: -1 | 1) => void;
  actions?: ReactNode;
  onClose?: () => void;
}) {
  const td = useT().todos.detail;
  return (
    <div className="shrink-0 border-b border-border-subtle bg-white px-5 py-2.5 sm:px-8">
      <div className="mx-auto flex max-w-[680px] flex-wrap items-center justify-between gap-2">
        <div className="flex min-h-7 flex-wrap items-center gap-1.5 text-xs">
          <span
            className={`inline-flex items-center gap-1.5 rounded-md px-2 py-0.5 text-xs font-medium leading-4 ${dInfo.id ? DOM_CLS.chip : "bg-stone-100 text-stone-600"}`}
            style={dInfo.id ? domStyle(dInfo.color) : undefined}
          >
            <span className={`h-1.5 w-1.5 rounded-full ${dInfo.id ? DOM_CLS.dot : "bg-stone-400"}`} />
            {dInfo.label}
          </span>
          <span className={`rounded-md px-2 py-0.5 text-xs font-medium leading-4 ${statusBadgeCls}`}>{statusText}</span>
          {priority && <span className={`rounded-md px-2 py-0.5 text-xs font-semibold leading-4 ${prioPillCls(priority)}`}>{priority}</span>}
          {extraBadges}
        </div>

        <div className="flex shrink-0 flex-wrap items-center gap-1">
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
          {onStepSelect && (actions || onClose) && (
            <span aria-hidden="true" className="mx-0.5 h-4 w-px bg-border-subtle" />
          )}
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
  if (domain && sourceIds.length > 0) {
    return (
      <MessageContext
        key={`${domain}|${sourceIds[0]}`}
        domain={domain}
        id={sourceIds[0]}
        before={0}
        after={0}
      />
    );
  }
  if (sourceIds[0]) return <p className="text-xs text-stone-400">{td.noDomain}</p>;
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
        <div ref={p.detailRef} tabIndex={-1} className="min-h-0 flex-1 overflow-y-auto px-6 py-6 focus-visible:outline-none sm:px-8 sm:py-7">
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
      now={p.now}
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
