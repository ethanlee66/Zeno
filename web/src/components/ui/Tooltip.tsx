import type { ReactElement, ReactNode } from "react";
import { Tooltip as RadixTooltip } from "radix-ui";
import { cn } from "../../utils/cn";
import { Kbd } from "./Kbd";

export function TooltipProvider({ children }: { children: ReactNode }) {
  return <RadixTooltip.Provider delayDuration={350} skipDelayDuration={150}>{children}</RadixTooltip.Provider>;
}

export interface TooltipProps {
  content?: ReactNode; shortcut?: string; side?: "top" | "bottom" | "left" | "right";
  align?: "start" | "center" | "end"; disabled?: boolean; children: ReactElement; className?: string;
  /** Shows no bubble for now. Unlike `disabled`, switching it does not mount the child again, so a press on it goes on. */
  muted?: boolean;
}

export function Tooltip({ content, shortcut, side = "top", align = "center", disabled, muted, children, className }: TooltipProps) {
  if (disabled || content === undefined || content === null || content === "") return children;
  return (
    <RadixTooltip.Root>
      <RadixTooltip.Trigger asChild>{children}</RadixTooltip.Trigger>
      {!muted && <RadixTooltip.Portal>
        <RadixTooltip.Content
          side={side} align={align} sideOffset={6} collisionPadding={8}
          className={cn("zeno-animate-zoom z-[90] flex max-w-xs origin-[var(--radix-tooltip-content-transform-origin)] items-center gap-1.5 whitespace-pre-line rounded-lg border border-white/10 bg-tooltip px-2.5 py-1.5 text-xs font-medium text-tooltip-ink shadow-lg", className)}
        >
          <span>{content}</span>
          {shortcut && <Kbd dark>{shortcut}</Kbd>}
        </RadixTooltip.Content>
      </RadixTooltip.Portal>}
    </RadixTooltip.Root>
  );
}
