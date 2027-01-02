import { useId, type ReactNode } from "react";
import { motion } from "motion/react";
import { cn } from "../../utils/cn";
import { SPRING_SNAPPY } from "../../utils/motion";
import { Tooltip } from "./Tooltip";

export interface SegmentedOption<T extends string = string> {
  value: T; label: ReactNode; count?: ReactNode; tooltip?: string; shortcut?: string;
}

export interface SegmentedControlProps<T extends string = string> {
  options: SegmentedOption<T>[]; value: T; onChange: (value: T) => void; size?: "sm" | "md"; className?: string;
  /** Takes the whole width, shared equally. */
  fill?: boolean;
}

export function SegmentedControl<T extends string = string>({ options, value, onChange, size = "sm", className, fill }: SegmentedControlProps<T>) {
  const pillId = useId();

  return (
    <div role="tablist" className={cn("min-w-0 items-center gap-0.5 rounded-lg bg-pill p-0.5", fill ? "flex" : "inline-flex", className)}>
      {options.map((opt) => {
        const active = opt.value === value;
        const btn = (
          <button
            key={opt.value} type="button" role="tab" aria-selected={active}
            onClick={() => onChange(opt.value)}
            className={cn(
              "relative inline-flex items-center gap-1 whitespace-nowrap rounded-md font-medium transition-colors duration-150",
              size === "sm" ? "px-2 py-1 text-xs" : "px-2.5 py-1 text-sub",
              fill && "flex-1 justify-center",
              active ? "text-stone-900" : "text-stone-500 hover:text-stone-900",
            )}
          >
            {active && (
              <motion.span
                layoutId={`seg-${pillId}`}
                transition={SPRING_SNAPPY}
                aria-hidden="true"
                className="pointer-events-none absolute inset-0 rounded-md bg-white shadow-pill-active"
              />
            )}
            <span className="relative z-10 inline-flex items-center gap-1">
              {opt.label}
              {opt.count !== undefined && <span className={cn("tabular-nums transition-colors duration-150", active ? "text-stone-500" : "text-stone-400")}>{opt.count}</span>}
            </span>
          </button>
        );
        return opt.tooltip ? <Tooltip key={opt.value} content={opt.tooltip} shortcut={opt.shortcut}>{btn}</Tooltip> : btn;
      })}
    </div>
  );
}
