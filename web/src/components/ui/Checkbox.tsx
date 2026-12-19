import { useEffect, useRef, useState } from "react";
import { Checkbox as RadixCheckbox } from "radix-ui";
import { domStyle } from "../../domains";
import { cn } from "../../utils/cn";

export interface CheckboxProps {
  checked: boolean; onCheckedChange: (checked: boolean) => void; color?: string; shape?: "square" | "circle"; size?: "sm" | "md";
  disabled?: boolean; "aria-label"?: string; className?: string; stopPropagation?: boolean;
}

export function Checkbox({ checked, onCheckedChange, color, shape = "square", size = "md", disabled, "aria-label": ariaLabel, className, stopPropagation }: CheckboxProps) {
  const isCircle = shape === "circle";
  const isSmall = size === "sm";
  const prevCheckedRef = useRef(checked);
  const [freshCheck, setFreshCheck] = useState(false);

  useEffect(() => {
    const wasChecked = prevCheckedRef.current;
    prevCheckedRef.current = checked;
    if (!wasChecked && checked) {
      setFreshCheck(true);
      const t = window.setTimeout(() => setFreshCheck(false), 460);
      return () => window.clearTimeout(t);
    }
    if (!checked) setFreshCheck(false);
  }, [checked]);

  return (
    <RadixCheckbox.Root
      checked={checked} onCheckedChange={(v) => onCheckedChange(v === true)} disabled={disabled}
      aria-label={ariaLabel} style={color ? domStyle(color) : undefined}
      onClick={(e) => { if (stopPropagation) e.stopPropagation(); }}
      className={cn(
        "relative flex shrink-0 items-center justify-center bg-white transition-[background-color,border-color,transform] duration-150 ease-out focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 disabled:cursor-not-allowed disabled:opacity-45",
        color ? "text-white" : "text-on-brand",
        isCircle
          ? (isSmall
              ? "h-4 w-4 rounded-full border-[1.4px] border-stone-300/85 active:scale-[0.86]"
              : "h-5 w-5 rounded-full border-[1.5px] border-stone-300/90 active:scale-[0.86]")
          : "h-4 w-4 rounded border border-stone-300 hover:border-stone-500 active:scale-90",
        isCircle && (color ? "hover:border-[var(--dom)] hover:bg-[color:color-mix(in_srgb,var(--dom)_14%,var(--surface-card))]" : "hover:border-brand hover:bg-brand-tint"),
        color ? "data-[state=checked]:border-[var(--dom)] data-[state=checked]:bg-[var(--dom)]" : "data-[state=checked]:border-brand data-[state=checked]:bg-brand",
        className,
      )}
    >
      {isCircle && freshCheck && (
        <span
          aria-hidden="true"
          className="zeno-check-ripple pointer-events-none absolute -inset-0.5 rounded-full border-2"
          style={{ borderColor: color || "var(--brand)" }}
        />
      )}
      <RadixCheckbox.Indicator className="flex items-center justify-center">
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true" className={isCircle && !isSmall ? "h-3 w-3" : "h-2.5 w-2.5"}>
          <path
            d="M3.2 8.4L6.4 11.6L12.8 4.8"
            pathLength={1}
            stroke="currentColor"
            strokeWidth={isCircle ? 2.5 : 2.8}
            strokeLinecap="round"
            strokeLinejoin="round"
            className={freshCheck ? "zeno-check-draw" : undefined}
          />
        </svg>
      </RadixCheckbox.Indicator>
    </RadixCheckbox.Root>
  );
}
