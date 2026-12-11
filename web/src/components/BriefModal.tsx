import { useId, useMemo, useRef, useState } from "react";
import { motion } from "motion/react";
import { FileText, X } from "lucide-react";
import { DOM_CLS, domStyle, useDomains } from "../domains";
import { useT } from "../i18n";
import type { BriefData, DomainId, DomainScope, TodoItem } from "../types";
import { SPRING_SNAPPY } from "../utils/motion";
import { BriefOverview, type OpenMessageFn } from "./BriefPanel";
import type { AskZenoLaunch } from "./DetailPane";
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, Tooltip } from "./ui";

/** Which archive entry to open: a concrete file (`YYYY-MM-DD.md`), the newest weekly review, or the latest brief. */
export interface BriefTarget { file?: string; weekly?: boolean; }

export interface BriefModalProps {
  target: BriefTarget | null; onClose: () => void;
  brief: BriefData; todos: Record<DomainId, TodoItem[]>; domainScope: DomainScope;
  onOpenMessage: OpenMessageFn; onGoToToday: () => void; onAskZeno: (launch?: AskZenoLaunch) => void;
}

export function BriefModal({ target, onClose, ...rest }: BriefModalProps) {
  const lastRef = useRef<{ target: BriefTarget; seq: number } | null>(null);
  if (target && target !== lastRef.current?.target) {
    lastRef.current = { target, seq: (lastRef.current?.seq ?? 0) + 1 };
  }
  const active = lastRef.current;
  const t = useT().brief;
  return (
    <Dialog open={Boolean(target)} onOpenChange={(open) => !open && onClose()}>
      {active && (
        <DialogContent className="flex h-[88vh] w-[calc(100vw-2rem)] max-w-4xl flex-col bg-[#fafaf8] sm:w-[calc(100vw-3rem)]" aria-label={t.modalTitle}>
          <BriefModalBody key={active.seq} target={active.target} onClose={onClose} {...rest} />
        </DialogContent>
      )}
    </Dialog>
  );
}

// Mounted per open, so the local domain filter re-initializes from the global scope every time.
function BriefModalBody({ target, onClose, brief, todos, domainScope, onOpenMessage, onGoToToday, onAskZeno }: BriefModalProps & { target: BriefTarget }) {
  const domains = useDomains();
  const tt = useT(), t = tt.brief;
  const [scope, setScope] = useState<DomainScope>(domainScope !== "all" && domains.byId[domainScope] ? domainScope : "all");
  const initialFile = useMemo(() => (target.weekly ? brief.weekly_history?.[0] : target.file), [target, brief.weekly_history]);
  const scopeIds: DomainScope[] = ["all", ...domains.list.map((d) => d.id)];
  const pillId = useId();

  return (
    <>
      <div className="flex shrink-0 items-center gap-3 border-b border-stone-200/80 bg-white px-4 py-2.5">
        <FileText className="h-4 w-4 shrink-0 text-stone-500" />
        <DialogTitle className="shrink-0 text-base font-semibold text-stone-900">{t.modalTitle}</DialogTitle>
        <DialogDescription className="sr-only">{t.modalDescription}</DialogDescription>
        <div className="min-w-0 flex-1 overflow-x-auto py-0.5">
          <div className="inline-flex items-center gap-0.5 rounded-lg bg-[#eae8e2] p-0.5" role="radiogroup" aria-label={t.scopeAria}>
            {scopeIds.map((id) => {
              const active = scope === id, isDomain = id !== "all";
              return (
                <button key={id} type="button" role="radio" aria-checked={active} onClick={() => setScope(id)} style={isDomain ? domStyle(domains.colorOf(id)) : undefined} className={`relative inline-flex shrink-0 items-center gap-1.5 rounded-md px-2 py-0.5 text-xs font-medium transition-colors duration-150 ${active ? "text-stone-900" : "text-stone-600 hover:text-stone-900"}`}>
                  {active && (
                    <motion.span
                      layoutId={`brief-scope-${pillId}`}
                      transition={SPRING_SNAPPY}
                      aria-hidden="true"
                      className="pointer-events-none absolute inset-0 rounded-md bg-white shadow-[0_1px_2px_rgba(28,25,23,0.08),0_0_0_0.5px_rgba(28,25,23,0.06)]"
                    />
                  )}
                  {isDomain && <span className={`relative z-10 h-1.5 w-1.5 shrink-0 rounded-full ${DOM_CLS.dot}`} />}
                  <span className="relative z-10">{isDomain ? domains.labelOf(id) : tt.common.all}</span>
                </button>
              );
            })}
          </div>
        </div>
        <Tooltip content={tt.common.close} shortcut="Esc">
          <Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={t.closeAria}><X className="h-4 w-4" /></Button>
        </Tooltip>
      </div>
      <div className="flex min-h-0 flex-1 flex-col">
        <BriefOverview
          key={initialFile ?? ""} brief={brief} domainScope={scope} onOpenMessage={onOpenMessage} todos={todos} initialFile={initialFile}
          onGoToToday={() => { onClose(); onGoToToday(); }}
          onAskZeno={(launch) => { onClose(); onAskZeno(launch); }}
        />
      </div>
    </>
  );
}
