import { cn } from "../../utils/cn";

/** A finished agent reply nobody opened yet; breathes until it is. */
export function UnseenDot({ className }: { className?: string }) {
  return (
    <span aria-hidden="true" className={cn("relative inline-flex size-1.5 shrink-0 rounded-full bg-emerald-500", className)}>
      <span className="zeno-unseen-pulse absolute inset-0 rounded-full bg-emerald-500" />
    </span>
  );
}
