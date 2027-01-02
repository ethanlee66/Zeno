import type { Messages } from "../../i18n";
import { cn } from "../../utils/cn";
import { RunningSpinner, Tooltip } from "../ui";

/** The last column has one width in every row, so the arrows before it line up; wider text goes before the arrow. */
export const END_CLS = "flex w-11 shrink-0 items-center justify-end pr-1.5 text-xs font-normal whitespace-nowrap text-stone-400 tabular-nums";

export const topicRowCls = (selected: boolean, compact?: boolean) => cn(
  "group flex items-center rounded-lg transition-colors",
  selected
    ? cn("font-medium text-stone-950", compact ? "bg-pill" : "bg-white shadow-pill-active")
    : "text-stone-700 hover:bg-pill/80 hover:text-stone-950 data-[state=open]:bg-pill/80",
);

/** The mark in a row's last column; null when nothing is going on, or when the row's note says it. */
export function sessionMark(t: Messages["ask"]["sessions"], { running, pendingPermission, unread }: { running?: boolean; pendingPermission?: boolean; unread?: boolean }) {
  if (pendingPermission) return null;
  if (running) return <Tooltip content={t.running}><RunningSpinner label={t.running} /></Tooltip>;
  if (unread) {
    return (
      <Tooltip content={t.unread}>
        <span role="img" className="inline-flex size-2 shrink-0 rounded-full bg-emerald-500" aria-label={t.unread} />
      </Tooltip>
    );
  }
  return null;
}
