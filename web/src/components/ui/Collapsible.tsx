import { useEffect, useState, type ReactNode } from "react";
import { cn } from "../../utils/cn";

export interface CollapsibleProps {
  open: boolean;
  children: ReactNode;
  className?: string;
  innerClassName?: string;
  /** Keep children unmounted until first open (saves work for rarely opened sections). */
  mountOnFirstOpen?: boolean;
}

/** Smooth height + opacity accordion matching ThinkingState's grid-template-rows transition. */
export function Collapsible({ open, children, className, innerClassName, mountOnFirstOpen = false }: CollapsibleProps) {
  const [everOpened, setEverOpened] = useState(open);
  const [settledOpen, setSettledOpen] = useState(open);
  useEffect(() => { if (open && !everOpened) setEverOpened(true); }, [open, everOpened]);
  useEffect(() => {
    if (!open) { setSettledOpen(false); return; }
    const t = window.setTimeout(() => setSettledOpen(true), 220);
    return () => window.clearTimeout(t);
  }, [open]);

  return (
    <div
      inert={!open}
      aria-hidden={!open}
      className={cn("grid transition-[grid-template-rows,opacity] duration-200 motion-reduce:transition-none", className)}
      style={{
        gridTemplateRows: open ? "1fr" : "0fr",
        opacity: open ? 1 : 0,
        transitionTimingFunction: "cubic-bezier(0.23, 1, 0.32, 1)",
      }}
    >
      <div className={cn("min-h-0", settledOpen ? "overflow-visible" : "overflow-hidden", innerClassName)}>
        {(!mountOnFirstOpen || everOpened) && children}
      </div>
    </div>
  );
}
