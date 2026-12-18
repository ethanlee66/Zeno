import type { ReactNode } from "react";
import { Dialog as RadixDialog } from "radix-ui";
import { cn } from "../../utils/cn";

export const Dialog = RadixDialog.Root;
export const DialogTitle = RadixDialog.Title;
export const DialogDescription = RadixDialog.Description;

export interface DialogContentProps {
  children: ReactNode; className?: string; overlayClassName?: string;
  forceMount?: true; open?: boolean; onBackdropClick?: () => void; "aria-label"?: string;
}

const OVERLAY_BASE = "zeno-animate-fade fixed inset-0 z-50 bg-stone-900/30 backdrop-blur-xs";
const SHEET_SIDE = {
  left: "zeno-animate-slide-left inset-y-0 left-0 w-[272px] border-r border-border-subtle bg-sidebar",
  right: "zeno-animate-slide-right inset-y-0 right-0 w-full max-w-[440px] border-l border-border-subtle",
  bottom: "zeno-animate-slide-up inset-x-0 bottom-0 h-[82dvh] rounded-t-2xl border-t border-border-subtle",
};

export function DialogContent({ children, className, overlayClassName, forceMount, open, onBackdropClick, "aria-label": ariaLabel }: DialogContentProps) {
  return (
    <RadixDialog.Portal forceMount={forceMount}>
      {forceMount ? (
        <div
          aria-hidden="true"
          onClick={(e) => { if (e.target === e.currentTarget) onBackdropClick?.(); }}
          className={cn(OVERLAY_BASE, overlayClassName, !open && "hidden")}
        />
      ) : (
        <RadixDialog.Overlay className={cn(OVERLAY_BASE, overlayClassName)} />
      )}
      <RadixDialog.Content
        forceMount={forceMount} aria-label={ariaLabel} aria-hidden={forceMount && open === false ? true : undefined}
        onPointerDownOutside={forceMount ? (e) => e.preventDefault() : undefined}
        onFocusOutside={forceMount ? (e) => e.preventDefault() : undefined}
        onInteractOutside={forceMount ? (e) => e.preventDefault() : undefined}
        onEscapeKeyDown={forceMount ? (e) => { if (!open) e.preventDefault(); } : undefined}
        className={cn(
          "zeno-animate-zoom fixed top-1/2 left-1/2 z-50 w-[calc(100vw-2rem)] max-w-xl -translate-x-1/2 -translate-y-1/2 overflow-hidden rounded-2xl border border-border-default bg-white shadow-2xl focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/20",
          forceMount && "data-[state=closed]:hidden data-[state=closed]:pointer-events-none",
          className,
        )}
      >
        {children}
      </RadixDialog.Content>
    </RadixDialog.Portal>
  );
}

/** `overlayClassName` raises the backdrop together with the panel (e.g. `z-[60]` for a sheet opened over another sheet). */
export interface SheetContentProps { side?: "left" | "right" | "bottom"; children: ReactNode; className?: string; overlayClassName?: string; "aria-label"?: string; }

export function SheetContent({ side = "right", children, className, overlayClassName, "aria-label": ariaLabel }: SheetContentProps) {
  return (
    <RadixDialog.Portal>
      <RadixDialog.Overlay className={cn("zeno-animate-fade fixed inset-0 z-40 bg-stone-900/25 backdrop-blur-[1px]", overlayClassName)} />
      <RadixDialog.Content aria-label={ariaLabel} className={cn("fixed z-40 flex flex-col border-border-subtle bg-white shadow-xl focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/20", SHEET_SIDE[side], className)}>
        {children}
      </RadixDialog.Content>
    </RadixDialog.Portal>
  );
}
