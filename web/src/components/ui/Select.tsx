import type { ReactNode } from "react";
import { Select as RadixSelect } from "radix-ui";
import { Check, ChevronDown } from "lucide-react";
import { domStyle } from "../../domains";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";

const EMPTY_VAL = "__zeno_empty__";

export interface SelectOption<T extends string = string> {
  value: T; label: string; description?: string; dotClass?: string; dotColor?: string; disabled?: boolean;
}

function OptionDot({ opt }: { opt: Pick<SelectOption, "dotClass" | "dotColor"> }) {
  if (opt.dotClass) return <span className={cn("h-1.5 w-1.5 shrink-0 rounded-full", opt.dotClass)} />;
  if (opt.dotColor) return <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--dom)]" style={domStyle(opt.dotColor)} />;
  return null;
}

export interface SelectProps<T extends string = string> {
  value: T; onValueChange: (value: T) => void; options: SelectOption<T>[];
  placeholder?: string; size?: "sm" | "md"; disabled?: boolean;
  "aria-label"?: string; triggerClassName?: string; contentClassName?: string;
  /** Shown on the trigger instead of the selected option. */
  triggerContent?: ReactNode;
}

export function Select<T extends string = string>({
  value, onValueChange, options, placeholder, size = "sm", disabled,
  "aria-label": ariaLabel, triggerClassName, contentClassName, triggerContent,
}: SelectProps<T>) {
  const t = useT();
  const encode = (v: string) => (v === "" ? EMPTY_VAL : v);
  const decode = (v: string) => (v === EMPTY_VAL ? "" : v) as T;
  const current = options.find((o) => o.value === value);

  return (
    <RadixSelect.Root value={encode(value)} onValueChange={(v) => onValueChange(decode(v))} disabled={disabled}>
      <RadixSelect.Trigger
        aria-label={ariaLabel}
        className={cn(
          "group inline-flex shrink-0 items-center justify-between gap-1.5 rounded-lg border border-border-default bg-white font-medium text-stone-700 transition hover:border-border-strong hover:bg-subtle focus:outline-none focus-visible:border-brand/55 focus-visible:ring-2 focus-visible:ring-brand/15 disabled:cursor-not-allowed disabled:opacity-50",
          size === "sm" ? "h-7 px-2.5 text-sub" : "h-8 px-3 text-sm",
          triggerClassName,
        )}
      >
        <span className="flex min-w-0 items-center gap-1.5 truncate">
          {current && !triggerContent && <OptionDot opt={current} />}
          <RadixSelect.Value placeholder={placeholder ?? t.common.pleaseSelect}>{triggerContent ?? current?.label ?? placeholder ?? t.common.pleaseSelect}</RadixSelect.Value>
        </span>
        <RadixSelect.Icon asChild><ChevronDown className="h-3.5 w-3.5 shrink-0 text-stone-400 transition-transform duration-150 group-data-[state=open]:rotate-180" /></RadixSelect.Icon>
      </RadixSelect.Trigger>
      <RadixSelect.Portal>
        <RadixSelect.Content
          position="popper" sideOffset={4} collisionPadding={8} data-zeno-popover=""
          className={cn("zeno-animate-zoom z-[70] max-h-72 min-w-[var(--radix-select-trigger-width)] origin-[var(--radix-select-content-transform-origin)] overflow-hidden rounded-xl border border-border-default bg-white p-1 shadow-lg", contentClassName)}
        >
          <RadixSelect.Viewport className="space-y-0.5">
            {options.map((opt) => (
              <RadixSelect.Item
                key={encode(opt.value)} value={encode(opt.value)} disabled={opt.disabled}
                className="relative flex cursor-pointer select-none items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-sub text-stone-700 transition focus-visible:outline-none data-[disabled]:pointer-events-none data-[disabled]:opacity-40 data-[highlighted]:bg-pill data-[highlighted]:text-stone-900 data-[state=checked]:font-semibold data-[state=checked]:text-stone-900"
              >
                <span className="flex min-w-0 items-center gap-2">
                  <OptionDot opt={opt} />
                  <span className="min-w-0">
                    <RadixSelect.ItemText>{opt.label}</RadixSelect.ItemText>
                    {opt.description && <span className="block text-xs font-normal text-stone-400">{opt.description}</span>}
                  </span>
                </span>
                <RadixSelect.ItemIndicator className="shrink-0 text-brand"><Check className="h-3.5 w-3.5" /></RadixSelect.ItemIndicator>
              </RadixSelect.Item>
            ))}
          </RadixSelect.Viewport>
        </RadixSelect.Content>
      </RadixSelect.Portal>
    </RadixSelect.Root>
  );
}
