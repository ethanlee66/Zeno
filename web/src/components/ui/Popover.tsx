import type { ComponentPropsWithoutRef } from "react";
import { Popover as RadixPopover } from "radix-ui";
import { cn } from "../../utils/cn";

export const Popover = RadixPopover.Root;
export const PopoverTrigger = RadixPopover.Trigger;
export const PopoverAnchor = RadixPopover.Anchor;

export function PopoverContent({ className, align = "end", sideOffset = 6, children, ...rest }: ComponentPropsWithoutRef<typeof RadixPopover.Content>) {
  return (
    <RadixPopover.Portal>
      <RadixPopover.Content
        align={align} sideOffset={sideOffset} collisionPadding={12} data-zeno-popover=""
        className={cn("zeno-animate-zoom z-[65] origin-[var(--radix-popover-content-transform-origin)] rounded-xl border border-border-default bg-white p-3 text-xs text-stone-800 shadow-xl focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/20", className)}
        {...rest}
      >
        {children}
      </RadixPopover.Content>
    </RadixPopover.Portal>
  );
}
