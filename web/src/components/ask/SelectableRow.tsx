import type { ReactNode } from "react";
import { motion } from "motion/react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import { EASE_OUT } from "../../utils/motion";
import { Checkbox } from "../ui";

function rowTone(selectable: boolean, selected: boolean): string {
  if (!selectable) return "opacity-45";
  if (selected) return "cursor-pointer bg-amber-50/80 ring-1 ring-amber-200/90";
  return "cursor-pointer hover:bg-stone-100/80";
}

/** A message that can be picked for the shared image; it looks as always until `selecting`. */
export function SelectableRow({ selecting, selectable, selected, onToggle, staggerOrder = 0, children }: {
  selecting: boolean; selectable: boolean; selected: boolean; onToggle: () => void; staggerOrder?: number; children: ReactNode;
}) {
  const t = useT().ask.shareBar;
  return (
    <div
      data-msg=""
      onClick={selecting && selectable ? onToggle : undefined}
      className={selecting ? cn("-mx-2.5 flex items-start gap-3 rounded-2xl px-2.5 py-2 transition-colors", rowTone(selectable, selected)) : undefined}
    >
      {selecting && (
        <motion.div
          initial={{ opacity: 0, x: -8, scale: 0.85 }}
          animate={{ opacity: 1, x: 0, scale: 1 }}
          transition={{ delay: staggerOrder * 0.028, duration: 0.2, ease: EASE_OUT }}
          className="shrink-0 pt-1"
        >
          {selectable
            ? <Checkbox shape="circle" checked={selected} onCheckedChange={onToggle} stopPropagation className="size-[22px] border-2 border-stone-400 bg-white shadow-sm" aria-label={selected ? t.unselectMsg : t.selectMsg} />
            : <span className="block size-[22px]" />}
        </motion.div>
      )}
      <div inert={selecting} className={selecting ? "pointer-events-none min-w-0 flex-1 select-none" : undefined}>
        {children}
      </div>
    </div>
  );
}
