import { forwardRef, type InputHTMLAttributes, type ReactNode, type TextareaHTMLAttributes } from "react";
import { useT } from "../../i18n";
import { X } from "lucide-react";
import { cn } from "../../utils/cn";

export interface InputProps extends Omit<InputHTMLAttributes<HTMLInputElement>, "size"> {
  size?: "sm" | "md"; leftIcon?: ReactNode; clearable?: boolean; onClear?: () => void; error?: boolean; wrapperClassName?: string;
}

const FIELD_BASE = "w-full border bg-white text-stone-900 placeholder:text-stone-400 transition focus:outline-none focus:ring-2 focus:ring-brand/15 disabled:cursor-not-allowed disabled:bg-stone-50";
const FIELD_BORDER = (error?: boolean) => (error ? "border-rose-300 focus:border-rose-500 focus:ring-rose-500/15" : "border-border-default focus:border-brand/55");

export const Input = forwardRef<HTMLInputElement, InputProps>(function Input(
  { size = "md", leftIcon, clearable, onClear, error, wrapperClassName, className, value, ...rest }, ref,
) {
  const t = useT();
  const showClear = Boolean(clearable && value && String(value).length > 0 && !rest.disabled);
  const inputEl = (
    <input
      ref={ref} value={value}
      className={cn(
        FIELD_BASE, "rounded-lg disabled:text-stone-400", FIELD_BORDER(error),
        size === "sm" ? "h-8 px-2.5 text-sm" : "h-9 px-3 text-sm",
        leftIcon && (size === "sm" ? "pl-7" : "pl-8"),
        clearable && (size === "sm" ? "pr-6" : "pr-8"),
        className,
      )}
      {...rest}
    />
  );
  if (!leftIcon && !clearable) return inputEl;
  return (
    <div className={cn("relative flex items-center", wrapperClassName)}>
      {leftIcon && <span className="pointer-events-none absolute left-2.5 flex items-center text-stone-400">{leftIcon}</span>}
      {inputEl}
      {showClear && (
        <button type="button" tabIndex={-1} aria-label={t.common.clear} onClick={() => onClear?.()} className="absolute right-1.5 flex h-5 w-5 items-center justify-center rounded text-stone-400 transition hover:bg-stone-100 hover:text-stone-700">
          <X className="h-3.5 w-3.5" />
        </button>
      )}
    </div>
  );
});

export interface TextareaProps extends TextareaHTMLAttributes<HTMLTextAreaElement> { error?: boolean; }

export const Textarea = forwardRef<HTMLTextAreaElement, TextareaProps>(function Textarea({ error, className, ...rest }, ref) {
  return <textarea ref={ref} className={cn(FIELD_BASE, "rounded-xl p-3 text-sm leading-relaxed", FIELD_BORDER(error), className)} {...rest} />;
});
