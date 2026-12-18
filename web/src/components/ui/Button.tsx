import { forwardRef, type ButtonHTMLAttributes } from "react";
import { Loader2 } from "lucide-react";
import { cn } from "../../utils/cn";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "soft" | "danger" | "danger-ghost";
export type ButtonSize = "xs" | "sm" | "md" | "icon-xs" | "icon-sm";
export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> { variant?: ButtonVariant; size?: ButtonSize; loading?: boolean; }

const VARIANT_CLS: Record<ButtonVariant, string> = {
  primary: "bg-brand text-on-brand hover:bg-brand-hover active:bg-brand-active shadow-brand-btn",
  secondary: "border border-border-default bg-white text-stone-700 hover:border-border-strong hover:bg-subtle hover:text-stone-900 shadow-2xs",
  ghost: "text-stone-600 hover:bg-pill hover:text-stone-900",
  soft: "bg-pill text-stone-700 hover:bg-pill-hover hover:text-stone-900",
  danger: "bg-rose-600 text-white hover:bg-rose-700 shadow-2xs",
  "danger-ghost": "text-stone-400 hover:bg-rose-50 hover:text-rose-600",
};

const SIZE_CLS: Record<ButtonSize, string> = {
  xs: "h-7 gap-1 rounded-md px-2 text-xs", sm: "h-7 gap-1.5 rounded-lg px-2.5 text-sub",
  md: "h-8 gap-1.5 rounded-lg px-3 text-sm", "icon-xs": "h-7 w-7 rounded-md", "icon-sm": "h-7 w-7 rounded-lg",
};

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { variant = "secondary", size = "sm", loading = false, disabled, className, children, type = "button", ...rest }, ref,
) {
  return (
    <button
      ref={ref} type={type} disabled={disabled || loading}
      className={cn(
        "inline-flex shrink-0 items-center justify-center whitespace-nowrap font-medium transition active:scale-[0.98] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 disabled:pointer-events-none disabled:opacity-45",
        VARIANT_CLS[variant], SIZE_CLS[size], className,
      )}
      {...rest}
    >
      {loading && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
      {children}
    </button>
  );
});
