import { Fragment, useRef, type KeyboardEvent, type ReactElement } from "react";
import { ContextMenu as RadixContextMenu } from "radix-ui";
import type { LucideIcon } from "lucide-react";
import { cn } from "../../utils/cn";

export interface ContextMenuItem {
  icon: LucideIcon; label: string; onSelect: () => void;
  disabled?: boolean; danger?: boolean;
  /** A line above this item. */
  separated?: boolean;
  /** The action moves the focus itself (an inline editor), so closing the menu must not take it back. */
  takesFocus?: boolean;
}

/** Shift+F10 opens the menu everywhere; macOS has no key of its own for it. */
function openByKey(e: KeyboardEvent<HTMLElement>) {
  if (e.key !== "F10" || !e.shiftKey) return;
  e.preventDefault();
  const at = (e.target as HTMLElement).getBoundingClientRect();
  e.target.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: at.left + 16, clientY: at.bottom }));
}

/** The menu of a row: right click, long press on a touch screen, or Shift+F10. `children` is the one element it belongs to. */
export function ContextMenu({ items, label, children }: { items: ContextMenuItem[]; label: string; children: ReactElement }) {
  // Runs once the menu is gone: a dialog or an editor that opens earlier would lose the focus to it.
  const picked = useRef<ContextMenuItem | null>(null);
  return (
    <RadixContextMenu.Root>
      <RadixContextMenu.Trigger asChild onKeyDown={openByKey}>{children}</RadixContextMenu.Trigger>
      <RadixContextMenu.Portal>
        <RadixContextMenu.Content
          aria-label={label} collisionPadding={8}
          onCloseAutoFocus={(e) => {
            const item = picked.current;
            picked.current = null;
            if (item?.takesFocus) e.preventDefault();
            item?.onSelect();
          }}
          className="zeno-animate-zoom z-[65] min-w-36 origin-[var(--radix-context-menu-content-transform-origin)] rounded-xl border border-border-default bg-white p-1 text-stone-800 shadow-xl focus:outline-none"
        >
          {items.map((item) => (
            <Fragment key={item.label}>
              {item.separated && <RadixContextMenu.Separator className="mx-1.5 my-1 h-px bg-border-subtle" />}
              <RadixContextMenu.Item
                disabled={item.disabled} onSelect={() => { picked.current = item; }}
                className={cn(
                  "flex cursor-default items-center gap-2 rounded-lg px-2.5 py-1.5 text-xs select-none outline-none data-[disabled]:opacity-40",
                  item.danger ? "text-rose-600 data-[highlighted]:bg-rose-50" : "data-[highlighted]:bg-pill data-[highlighted]:text-stone-950",
                )}
              >
                <item.icon className={cn("h-3.5 w-3.5 shrink-0", !item.danger && "text-stone-500")} aria-hidden="true" />{item.label}
              </RadixContextMenu.Item>
            </Fragment>
          ))}
        </RadixContextMenu.Content>
      </RadixContextMenu.Portal>
    </RadixContextMenu.Root>
  );
}
