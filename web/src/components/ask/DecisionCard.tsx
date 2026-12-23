import type { ReactNode } from "react";
import { ChevronDown, type LucideIcon } from "lucide-react";
import { cn } from "../../utils/cn";

export type DecisionCardState = "pending" | "done" | "muted" | "danger";
export type DecisionCardAccent = "indigo" | "amber";
export type StatusPillTone = "pending" | "running" | "success" | "danger" | "muted";

const DONE_C = "border-emerald-300/85 bg-gradient-to-br from-emerald-100/75 via-emerald-50/65 to-white";
const MUTED_C = "border-stone-200/90 bg-gradient-to-br from-stone-100/75 via-stone-50/70 to-white opacity-80";
const DANGER_C = "border-rose-300/80 bg-gradient-to-br from-rose-100/70 via-rose-50/60 to-white";

const CARD_CLS: Record<DecisionCardState, Record<DecisionCardAccent, string>> = {
  pending: {
    indigo: "border-indigo-200 bg-gradient-to-br from-indigo-100/75 via-indigo-50/65 to-white shadow-[0_1px_2px_rgba(0,0,0,0.03)]",
    amber: "border-amber-200 bg-gradient-to-br from-amber-100/70 via-amber-50/60 to-white shadow-[0_1px_2px_rgba(0,0,0,0.03)]",
  },
  done: { indigo: DONE_C, amber: DONE_C }, muted: { indigo: MUTED_C, amber: MUTED_C }, danger: { indigo: DANGER_C, amber: DANGER_C },
};
const TILE_CLS: Record<DecisionCardState, Record<DecisionCardAccent, string>> = {
  pending: { indigo: "bg-indigo-200/70 text-indigo-700", amber: "bg-amber-200/70 text-amber-800" },
  done: { indigo: "bg-emerald-200/75 text-emerald-800", amber: "bg-emerald-200/75 text-emerald-800" },
  muted: { indigo: "bg-stone-200/80 text-stone-500", amber: "bg-stone-200/80 text-stone-500" },
  danger: { indigo: "bg-rose-200/70 text-rose-700", amber: "bg-rose-200/70 text-rose-700" },
};
const PILL_CLS: Record<StatusPillTone, string> = {
  pending: "border-amber-200 bg-amber-50 text-amber-800", running: "border-indigo-200 bg-indigo-50 text-indigo-700",
  success: "border-emerald-300 bg-emerald-100/70 text-emerald-800", danger: "border-rose-200 bg-rose-50 text-rose-700",
  muted: "border-stone-200 bg-stone-100 text-stone-500",
};

export function DecisionCard({ state, accent = "amber", icon: Icon, title, chips, status, compact = false, active = false, bottomBar, className, children }: {
  state: DecisionCardState; accent?: DecisionCardAccent; icon: LucideIcon; title: ReactNode;
  chips?: ReactNode; status?: ReactNode; compact?: boolean; active?: boolean; bottomBar?: ReactNode; className?: string; children?: ReactNode;
}) {
  return (
    <div className={cn("relative overflow-hidden rounded-xl border transition-colors duration-200", CARD_CLS[state][accent], compact ? "p-3.5" : "p-4", className)}>
      {active && (
        <div aria-hidden="true" className={cn("pointer-events-none absolute inset-x-0 top-0 h-[2px] overflow-hidden", accent === "indigo" ? "bg-indigo-100/70" : "bg-amber-100/70")}>
          <div className={cn("zeno-sheen-bar h-full w-2/5 rounded-full bg-gradient-to-r from-transparent to-transparent", accent === "indigo" ? "via-indigo-500/80" : "via-amber-500/80")} />
        </div>
      )}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          <span className={cn("flex h-6 w-6 shrink-0 items-center justify-center rounded-lg transition-colors duration-200", TILE_CLS[state][accent])}><Icon className="h-3.5 w-3.5" /></span>
          <div className="flex min-w-0 flex-wrap items-center gap-1.5 text-sm font-semibold text-stone-900">{title}{chips}</div>
        </div>
        {status}
      </div>
      {children}
      {bottomBar}
    </div>
  );
}

export const CardChip = ({ children, className }: { children: ReactNode; className?: string }) => (
  <span className={cn("rounded-full border border-stone-200 bg-white px-2 py-0.5 text-xs font-medium leading-4 text-stone-500", className)}>{children}</span>
);

export const StatusPill = ({ tone, icon: Icon, spin = false, children }: { tone: StatusPillTone; icon?: LucideIcon; spin?: boolean; children: ReactNode }) => (
  <span className={cn("inline-flex shrink-0 items-center gap-1 rounded-full border px-2 py-0.5 text-xs font-medium leading-4", PILL_CLS[tone])}>
    {Icon && <Icon className={cn("h-3 w-3", spin && "animate-spin")} />}{children}
  </span>
);

/** One-row form of a settled card; a click opens the full card. */
export const FoldedCard = ({ icon: Icon, iconClass = "text-emerald-600", title, meta, onOpen }: {
  icon: LucideIcon; iconClass?: string; title: ReactNode; meta?: ReactNode; onOpen: () => void;
}) => (
  <button
    type="button" aria-expanded={false} onClick={onOpen}
    className="flex w-full min-w-0 items-center gap-2 rounded-xl border border-stone-200/90 bg-white px-3 py-2 text-left transition-colors hover:bg-stone-50"
  >
    <Icon className={cn("h-4 w-4 shrink-0", iconClass)} aria-hidden="true" />
    <span className="min-w-0 flex-1 truncate text-sm text-stone-800">{title}</span>
    {meta && <span className="flex min-w-0 max-w-[50%] shrink-0 items-center gap-2 text-xs text-stone-500">{meta}</span>}
    <ChevronDown className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
  </button>
);

export const FoldButton = ({ label, onFold }: { label: string; onFold: () => void }) => (
  <button type="button" aria-expanded aria-label={label} onClick={onFold} className="inline-flex size-6 shrink-0 items-center justify-center rounded-md text-stone-400 transition hover:bg-stone-200/50 hover:text-stone-700">
    <ChevronDown className="h-3.5 w-3.5 rotate-180" aria-hidden="true" />
  </button>
);
