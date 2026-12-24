import { ListFilter, X } from "lucide-react";
import { useT } from "../i18n";
import { cn } from "../utils/cn";
import type { AttentionCounts, AttentionKind } from "../utils/todoMeta";
import { Select, Tooltip, type SelectOption } from "./ui";

const KINDS: AttentionKind[] = ["overdue", "today"];
const URGENT_CLS: Record<AttentionKind, string> = {
  overdue: "text-rose-600 hover:text-rose-700",
  today: "text-amber-700 hover:text-amber-800",
};

export interface AttentionFilterProps {
  counts: AttentionCounts;
  total: number;
  value: AttentionKind | null;
  onPick: (kind: AttentionKind) => void;
  onClear: () => void;
}

/** Queue filter: names the most urgent kind there is, and turns dark with a clear button while it filters. */
export function AttentionFilter({ counts, total, value, onPick, onClear }: AttentionFilterProps) {
  const tc = useT().todos.cockpit;
  const shown = value ?? KINDS.find((kind) => counts[kind] > 0);
  if (!shown) return null;

  const label = (kind: AttentionKind): string => `${tc.attentionKind[kind]} ${counts[kind]}`;
  const options: SelectOption<AttentionKind | "all">[] = [
    { value: "all", label: `${tc.attentionAll} ${total}` },
    ...KINDS.map((kind) => ({ value: kind, label: label(kind), disabled: counts[kind] === 0 && kind !== value })),
  ];
  function change(next: AttentionKind | "all"): void {
    if (next === "all") onClear();
    else if (next !== value) onPick(next);
  }

  return (
    <div className={cn("inline-flex h-7 shrink-0 items-center rounded-lg", value && "bg-stone-800 text-stone-50")}>
      <Select
        value={value ?? "all"}
        onValueChange={change}
        options={options}
        aria-label={`${tc.attentionFilterAria} · ${label(shown)}`}
        triggerContent={(
          <span className="inline-flex items-center gap-1 tabular-nums">
            <ListFilter className="h-3.5 w-3.5" aria-hidden="true" />
            <span className="@max-[22rem]:hidden">{tc.attentionKind[shown]}</span>
            {counts[shown]}
          </span>
        )}
        triggerClassName={cn(
          "h-7 gap-1 border-transparent bg-transparent px-1.5 shadow-none hover:border-transparent",
          value ? "text-stone-50 hover:bg-transparent focus-visible:border-transparent focus-visible:bg-white/15 focus-visible:ring-0" : cn("hover:bg-pill", URGENT_CLS[shown]),
        )}
      />
      {value && (
        <Tooltip content={tc.attentionClear}>
          <button type="button" onClick={onClear} aria-label={tc.attentionClear} className="mr-1 flex size-5 items-center justify-center rounded-md opacity-70 transition hover:opacity-100 focus-visible:ring-2 focus-visible:ring-brand/25 focus-visible:outline-none">
            <X className="h-3 w-3" aria-hidden="true" />
          </button>
        </Tooltip>
      )}
    </div>
  );
}
