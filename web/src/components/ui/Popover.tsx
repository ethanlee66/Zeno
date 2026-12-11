import type { ComponentPropsWithoutRef } from "react";
import { Popover as RadixPopover } from "radix-ui";
import { cn } from "../../utils/cn";

export const Popover = RadixPopover.Root;
export const PopoverTrigger = RadixPopover.Trigger;

export function PopoverContent({ className, align = "end", sideOffset = 6, children, ...rest }: ComponentPropsWithoutRef<typeof RadixPopover.Content>) {
  return (
    <RadixPopover.Portal>
      <RadixPopover.Content
        align={align} sideOffset={sideOffset} collisionPadding={12} data-zeno-popover=""
        className={cn("zeno-animate-zoom z-[65] origin-[var(--radix-popover-content-transform-origin)] rounded-xl border border-stone-200 bg-white p-3 text-xs text-stone-800 shadow-xl outline-none", className)}
        {...rest}
      >
        {children}
      </RadixPopover.Content>
    </RadixPopover.Portal>
  );
}
