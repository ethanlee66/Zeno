import type { ReactNode } from "react";
import { cn } from "../../utils/cn";

export function Kbd({ children, dark, className }: { children: ReactNode; dark?: boolean; className?: string }) {
  return (
    <kbd className={cn("inline-flex items-center justify-center rounded px-1 py-px font-mono text-2xs font-medium leading-none", dark ? "bg-white/15 text-white/90" : "border border-stone-200/80 bg-stone-100/90 text-stone-500", className)}>
      {children}
    </kbd>
  );
}
