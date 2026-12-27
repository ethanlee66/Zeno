import { CircleAlert, CircleCheck, ClipboardList, MessageCircleQuestion, ShieldQuestion } from "lucide-react";
import { useT } from "../i18n";
import { formatRelative } from "../i18n/format";
import { FailedDetail, FinishedDetail, PermissionDetail, PlanDetail, QuestionDetail, type DetailProps } from "./details";
import type { WaitingItem, WaitingKind } from "./types";

const KINDS: Record<WaitingKind, { icon: typeof CircleCheck; Detail: (p: DetailProps) => React.ReactNode }> = {
  permission: { icon: ShieldQuestion, Detail: PermissionDetail },
  question: { icon: MessageCircleQuestion, Detail: QuestionDetail },
  plan: { icon: ClipboardList, Detail: PlanDetail },
  finished: { icon: CircleCheck, Detail: FinishedDetail },
  failed: { icon: CircleAlert, Detail: FailedDetail },
};

/** One thing that waits for the owner. A click unfolds it, a click on the unfolded title goes to the console. */
export function WaitingRow({ item, open, wasOpen, settled, onOpen }: {
  item: WaitingItem; open: boolean;
  /** Keeps what was read on screen while the row folds. */
  wasOpen: boolean;
  settled: boolean; onOpen: () => void;
}) {
  const t = useT().tray;
  const { icon: Icon, Detail } = KINDS[item.kind];
  return (
    <div className="tray-fold" data-open={!settled} inert={settled}>
      <div>
        <button
          type="button" className="tray-row min-h-9" aria-expanded={open} title={item.title}
          onClick={() => (open ? window.zenoDesktop?.panel?.open(item.action) : onOpen())}
        >
          <Icon className={`size-4 shrink-0 ${open ? "text-brand-ink" : "text-stone-500"}`} strokeWidth={1.8} aria-label={t.kinds[item.kind]} />
          <span className={`min-w-0 flex-1 truncate text-sm ${open ? "font-semibold" : ""}`}>{item.title}</span>
          {item.at !== null && <span className="shrink-0 text-xs text-stone-500 tabular-nums">{formatRelative(item.at)}</span>}
        </button>
        <div className="tray-fold" data-open={open} inert={!open}>
          <div className="pr-2 pl-[33px]">{(open || wasOpen) && <Detail item={item} active={open && !settled} />}</div>
        </div>
      </div>
    </div>
  );
}
