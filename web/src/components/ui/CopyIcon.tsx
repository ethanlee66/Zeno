import { Check, Copy } from "lucide-react";
import { cn } from "../../utils/cn";

export interface CopyIconProps {
  copied: boolean;
  className?: string;
  checkClassName?: string;
}

/** Layered Copy <-> Check icon cross-morph with zero layout shift. */
export function CopyIcon({ copied, className = "h-3.5 w-3.5", checkClassName = "text-emerald-600" }: CopyIconProps) {
  return (
    <span aria-hidden="true" className={cn("relative inline-flex shrink-0 items-center justify-center", className)}>
      <Copy
        className={cn(
          "size-full transition-[opacity,transform] duration-200 ease-out motion-reduce:transition-none",
          copied ? "scale-50 -rotate-12 opacity-0" : "scale-100 rotate-0 opacity-100",
        )}
      />
      <Check
        className={cn(
          "absolute inset-0 size-full transition-[opacity,transform] duration-200 ease-out motion-reduce:transition-none",
          checkClassName,
          copied ? "scale-100 rotate-0 opacity-100" : "scale-50 rotate-12 opacity-0",
        )}
      />
    </span>
  );
}
