import type { ReactNode } from "react";
import { cn } from "../../utils/cn";

export function Kbd({ children, dark, className }: { children: ReactNode; dark?: boolean; className?: string }) {
  return (
    <kbd className={cn("inline-flex items-center justify-center rounded px-1.5 py-px font-mono text-xs font-medium leading-4", dark ? "bg-white/15 text-white/90" : "border border-border-default bg-pill text-stone-500", className)}>
      {children}
    </kbd>
  );
}
