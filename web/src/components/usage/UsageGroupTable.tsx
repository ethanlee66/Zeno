import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import { ProviderIcon } from "../ask/engineDisplay";
import { cacheHitOf, metricOf, tokensOf, type UsageDim, type UsageGroup } from "./usageData";
import { fmtCompact, fmtCount, fmtPct, fmtUsd, type UsageMetric } from "./usageFormat";

interface UsageGroupTableProps {
  dim: UsageDim; groups: UsageGroup[]; total: number; metric: UsageMetric; showCost: boolean;
  selected: string | undefined; onSelect: (key: string | undefined) => void;
}

const NUM = "py-2.5 pl-3 text-right tabular-nums";
const WIDE = "hidden md:table-cell";

/** Legend, breakdown and filter in one: the swatches name the chart's colors, a click narrows the page to that row. */
export function UsageGroupTable({ dim, groups, total, metric, showCost, selected, onSelect }: UsageGroupTableProps) {
  const t = useT().usage;
  const count = (v: number) => (v > 0 ? fmtCompact(v) : "—");
  return (
    <table className="w-full table-fixed border-collapse text-sm">
      <thead>
        <tr className="border-b border-border-subtle text-xs text-stone-500 [&>th]:font-medium">
          <th className="py-2 pl-2 text-left">{t.dims[dim]}</th>
          <th className="w-24 py-2 pl-3 text-left sm:w-52">{t.share}</th>
          <th className={cn(NUM, WIDE, "w-20 py-2")}>{t.calls}</th>
          <th className={cn(NUM, WIDE, "w-24 py-2")}>{t.newInput}</th>
          <th className={cn(NUM, WIDE, "w-24 py-2")}>{t.cacheHit}</th>
          <th className={cn(NUM, WIDE, "w-20 py-2")}>{t.output}</th>
          {showCost && <th className={cn(NUM, "w-24 py-2")}>{t.cost}</th>}
          <th className={cn(NUM, "w-20 py-2 pr-2")}>{t.metrics.tokens}</th>
        </tr>
      </thead>
      <tbody>
        {groups.map((g) => {
          const value = metricOf(g, metric), share = total > 0 ? value / total : 0, hit = cacheHitOf(g), active = g.key === selected;
          return (
            <tr
              key={g.key} onClick={() => onSelect(active ? undefined : g.key)}
              className={cn("cursor-pointer border-b border-border-subtle text-stone-600 transition last:border-0 hover:bg-subtle", active && "bg-subtle", selected !== undefined && !active && "opacity-50 hover:opacity-100")}
            >
              <td className="py-2.5 pl-2">
                {/* No handler here: the click (mouse or keyboard) bubbles to the row. */}
                <button type="button" aria-pressed={active} className="flex max-w-full items-center gap-2 rounded-sm text-left">
                  <span aria-hidden="true" className="h-2.5 w-2.5 shrink-0 rounded-xs" style={{ background: g.color }} />
                  {(dim === "model" || dim === "provider") && <ProviderIcon engine={g.engine} provider={g.provider} size={15} />}
                  <span className="truncate font-medium text-stone-900" title={g.label}>{g.label}</span>
                </button>
              </td>
              <td className="py-2.5 pl-3">
                <div className="flex items-center gap-3">
                  <div aria-hidden="true" className="hidden h-1.5 flex-1 overflow-hidden rounded-full bg-stone-100 sm:block">
                    <div className="h-full rounded-full" style={{ width: `${share * 100}%`, minWidth: share > 0 ? 3 : 0, background: g.color }} />
                  </div>
                  <span className="w-12 shrink-0 text-right tabular-nums">{value > 0 ? fmtPct(share) : "—"}</span>
                </div>
              </td>
              <td className={cn(NUM, WIDE)}>{fmtCount(g.calls)}</td>
              <td className={cn(NUM, WIDE)}>{count(g.input)}</td>
              <td className={cn(NUM, WIDE)}>{hit === null ? "—" : fmtPct(hit)}</td>
              <td className={cn(NUM, WIDE)}>{count(g.output)}</td>
              {showCost && <td className={cn(NUM, metric === "cost" && "font-medium text-stone-900")}>{g.cost === null ? "—" : fmtUsd(g.cost)}</td>}
              <td className={cn(NUM, "pr-2", metric === "tokens" && "font-medium text-stone-900")}>{count(tokensOf(g))}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}
