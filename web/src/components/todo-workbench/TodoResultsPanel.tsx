import { useEffect, useState, type KeyboardEvent, type ReactNode } from "react";
import { ChevronDown, Package, PenLine } from "lucide-react";
import { useT } from "../../i18n";
import type { ActionProposal, Draft } from "../../types";
import { cn } from "../../utils/cn";
import { readJsonStorage, writeJsonStorage } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { hasDeliveryContent, TaskDeliveryPanel } from "../TaskSessionSections";
import { Button, Tooltip } from "../ui";

const SEEN_KEY = "zeno.todo.resultsSeen";
const MAX_SEEN = 200;

const readSeen = (): Record<string, string> => {
  const raw = readJsonStorage<unknown>(SEEN_KEY, null);
  return raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, string> : {};
};

function markSeen(key: string, version: string) {
  const { [key]: prev, ...rest } = readSeen();
  if (prev !== version) writeJsonStorage(SEEN_KEY, Object.fromEntries([...Object.entries(rest).slice(1 - MAX_SEEN), [key, version]]));
}

export interface TodoResults {
  /** Sessions with something delivered, newest first. */
  deliveries: ActionProposal[];
  draft: Draft | null;
  /** Changes with every new file version and draft text; empty when there is nothing to show. */
  version: string;
}

export function todoResults(proposals: ActionProposal[], draft: Draft | null): TodoResults {
  const deliveries = proposals.filter(hasDeliveryContent).reverse();
  const files = deliveries.map((p) => `${p.id}:${(p.receipt?.delivery?.files ?? []).map((f) => f.sha256 || `${f.name}:${f.size}`).join(",")}`);
  return { deliveries, draft, version: [...files, ...(draft ? [`${draft.id}:${draft.updated_at}`] : [])].join("|") };
}

/** Top-bar button: what the to-do has produced so far; opens and closes {@link TodoResultsPanel}. */
export function TodoResultsToggle({ entityKey, results, open, onToggle }: {
  entityKey: string; results: TodoResults; open: boolean; onToggle: () => void;
}) {
  const tw = useT().todos.workbench;
  const { deliveries, draft, version } = results;
  useEffect(() => { if (open && version) markSeen(entityKey, version); }, [open, entityKey, version]);
  if (!version) return null;
  const files = deliveries.reduce((n, p) => n + (p.receipt?.delivery?.files.length ?? 0), 0);
  const isNew = !open && readSeen()[entityKey] !== version;
  return (
    <Tooltip content={open ? tw.resultsCollapse : tw.resultsExpand}>
      <Button variant="secondary" size="sm" aria-expanded={open} aria-label={open ? tw.resultsCollapse : tw.resultsExpand} onClick={onToggle} className="relative">
        {deliveries.length > 0 && (
          <span className="inline-flex items-center gap-1 tabular-nums"><Package className="h-3.5 w-3.5" aria-hidden="true" />{files || null}</span>
        )}
        {draft && (
          <span className={cn("inline-flex items-center gap-1", draft.status === "draft" && "text-amber-700")}>
            <PenLine className="h-3.5 w-3.5" aria-hidden="true" />{tw.resultsDraft}
          </span>
        )}
        <ChevronDown className={cn("h-3 w-3 text-ink-3 transition-transform", open && "rotate-180")} aria-hidden="true" />
        {isNew && <span role="status" aria-label={tw.resultsNew} className="absolute -top-0.5 -right-0.5 h-2 w-2 rounded-full bg-brand ring-2 ring-white" />}
      </Button>
    </Tooltip>
  );
}

/** Drops down under the top bar and stays until it is closed again, so the owner can keep chatting next to it. The draft
 *  (`children`) stays mounted while closed: keyboard shortcuts reach it, and unsaved typing is kept. */
export function TodoResultsPanel({ results, open, onClose, onToast, children }: {
  results: TodoResults; open: boolean; onClose: () => void; onToast?: ToastFn; children: ReactNode;
}) {
  const tw = useT().todos.workbench;
  const [opened, setOpened] = useState(false);
  if (open && !opened) setOpened(true);
  const shown = open && Boolean(results.version);

  function handleKeyDown(e: KeyboardEvent) {
    if (e.key !== "Escape" || e.defaultPrevented || e.nativeEvent.isComposing) return;
    e.preventDefault();
    e.stopPropagation();
    onClose();
  }

  return (
    <div className="relative z-20 h-0 shrink-0 px-3 sm:px-8">
      <div className="relative mx-auto max-w-[680px]">
        <section
          hidden={!shown}
          aria-label={tw.resultsTitle}
          onKeyDown={handleKeyDown}
          className="beautiful-ui zeno-animate-zoom absolute top-2 right-0 max-h-[min(60vh,560px)] w-[440px] max-w-full origin-top-right space-y-3 overflow-y-auto rounded-xl border border-border-default bg-white p-3 shadow-xl"
        >
          {children}
          {opened && results.deliveries.map((p) => <TaskDeliveryPanel key={p.id} proposal={p} bare onToast={onToast} />)}
        </section>
      </div>
    </div>
  );
}
