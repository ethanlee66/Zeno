import type { HTMLAttributes, ReactNode } from "react";
import { DOM_CLS, domStyle } from "../../domains";
import { cn } from "../../utils/cn";

export type BadgeTone = "neutral" | "danger" | "warn" | "success" | "indigo" | "violet" | "dark" | "brand";

const TONE: Record<BadgeTone, [string, string]> = {
  neutral: ["bg-pill text-stone-600", "border border-border-default"],
  danger: ["bg-rose-50 text-rose-700", "border border-rose-200/80"],
  warn: ["bg-amber-50 text-amber-700", "border border-amber-200/80"],
  success: ["bg-emerald-50 text-emerald-700", "border border-emerald-200/80"],
  indigo: ["bg-indigo-50 text-indigo-600", "border border-indigo-200/80"],
  violet: ["bg-ai-tint text-ai-ink", "border border-ai-border"],
  dark: ["bg-stone-900 text-white", "border border-stone-900"],
  brand: ["bg-brand-tint text-brand-ink", "border border-brand-border"],
};

export interface BadgeProps extends HTMLAttributes<HTMLSpanElement> {
  tone?: BadgeTone; color?: string; ring?: boolean; dot?: string; children: ReactNode;
}

export function Badge({ tone = "neutral", color, ring = false, dot, className, style, children, ...rest }: BadgeProps) {
  return (
    <span
      className={cn(
        "inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-md px-2 py-0.5 text-xs font-medium leading-4",
        color ? DOM_CLS.chip : TONE[tone][0],
        ring && (color ? DOM_CLS.ring : TONE[tone][1]),
        className,
      )}
      style={color ? { ...domStyle(color), ...style } : style}
      {...rest}
    >
      {dot && <span className={cn("h-1.5 w-1.5 shrink-0 rounded-full", dot)} />}
      {children}
    </span>
  );
}
