import { useId } from "react";
import { Switch as RadixSwitch } from "radix-ui";
import { cn } from "../../utils/cn";

export interface SwitchProps { checked: boolean; onCheckedChange: (checked: boolean) => void; label?: string; disabled?: boolean; className?: string; "aria-label"?: string; }

export function Switch({ checked, onCheckedChange, label, disabled, className, "aria-label": ariaLabel }: SwitchProps) {
  const id = useId();
  return (
    <div className={cn("inline-flex items-center gap-2", className)}>
      <RadixSwitch.Root
        id={id} checked={checked} onCheckedChange={onCheckedChange} disabled={disabled} aria-label={ariaLabel}
        className="group/sw relative inline-flex h-4 w-7 shrink-0 cursor-pointer items-center rounded-full bg-stone-300 transition-colors duration-200 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 disabled:cursor-not-allowed disabled:opacity-45 data-[state=checked]:bg-brand"
      >
        <RadixSwitch.Thumb className="zeno-switch-thumb block h-3 w-3 translate-x-0.5 rounded-full shadow-xs transition-[transform,width] duration-200 ease-[cubic-bezier(0.34,1.35,0.64,1)] motion-reduce:transition-none group-active/sw:w-3.5 data-[state=checked]:translate-x-3.5 group-active/sw:data-[state=checked]:translate-x-3" />
      </RadixSwitch.Root>
      {label && (
        <label htmlFor={id} className={cn("select-none text-xs text-stone-600", disabled ? "cursor-not-allowed opacity-50" : "cursor-pointer hover:text-stone-900")}>
          {label}
        </label>
      )}
    </div>
  );
}
