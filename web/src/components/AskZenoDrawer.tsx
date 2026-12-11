import { useEffect } from "react";
import { useT } from "../i18n";
import type { DomainId, DomainScope } from "../types";
import type { ToastFn } from "../utils/useTodoActions";
import { AskZenoWorkspace } from "./ask/AskZenoWorkspace";
import type { BriefTarget } from "./BriefModal";
import type { AskZenoController } from "./ask/useAskZeno";
import { Dialog, DialogDescription, DialogTitle, SheetContent } from "./ui";

export type { AskZenoTarget } from "./ask/useAskZeno";

export interface AskZenoDrawerProps {
  open: boolean; onClose: () => void; onExpandToPage?: () => void; domainScope?: DomainScope;
  controller: AskZenoController; onToast: ToastFn; onOpenMessage: (domain: DomainId, id: string) => void; onTodoChanged?: () => void;
  onOpenBrief?: (target: BriefTarget) => void;
}

export function AskZenoDrawer({ open, onClose, controller, ...rest }: AskZenoDrawerProps) {
  const t = useT();
  const { refreshEngines, ensureDefaultSession } = controller;
  useEffect(() => {
    if (!open) return;
    void refreshEngines();
    ensureDefaultSession();
  }, [open, refreshEngines, ensureDefaultSession]);

  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <SheetContent side="right" className="max-w-[560px]" aria-label={t.shell.askZeno}>
        <DialogTitle className="sr-only">{t.shell.askZeno}</DialogTitle>
        <DialogDescription className="sr-only">{t.shell.askZenoDescription}</DialogDescription>
        <AskZenoWorkspace controller={controller} mode="drawer" onClose={onClose} {...rest} />
      </SheetContent>
    </Dialog>
  );
}
