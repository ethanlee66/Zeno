import { useState, type KeyboardEvent } from "react";
import { useT } from "../../i18n";
import { cn } from "../../utils/cn";
import type { UsageSeries } from "./usageData";
import { bucketLabel } from "./usageFormat";

interface UsageBarChartProps {
  buckets: string[]; series: UsageSeries[]; selected: string | null; onSelect: (bucket: string | null) => void;
  formatValue: (v: number) => string; formatAxis: (v: number) => string; integer: boolean;
}

/** Segments under this share of the plot height would be thinner than a pixel; only a column's largest is kept then. */
const MIN_SEGMENT = 0.004;
const X_LABELS = 5;

function niceTicks(max: number, integer: boolean): number[] {
  const top = max > 0 ? max : 1, raw = top / 4, mag = 10 ** Math.floor(Math.log10(raw)), norm = raw / mag;
  let step = ([1, 2, 2.5, 5].find((c) => norm <= c) ?? 10) * mag;
  if (integer) step = Math.max(1, Math.ceil(step));
  return Array.from({ length: Math.max(1, Math.ceil(top / step - 1e-9)) + 1 }, (_, i) => i * step);
}

/** Stacked columns over time. Each column is a button: hover or focus reads it, click narrows the page to it. */
export function UsageBarChart({ buckets, series, selected, onSelect, formatValue, formatAxis, integer }: UsageBarChartProps) {
  const t = useT().usage;
  const [active, setActive] = useState<number | null>(null);
  const n = buckets.length;
  const totals = buckets.map((_, i) => series.reduce((sum, s) => sum + s.values[i], 0));
  const max = Math.max(0, ...totals), peak = max > 0 ? totals.indexOf(max) : -1;
  const ticks = niceTicks(max, integer), top = ticks[ticks.length - 1];
  const largest = buckets.map((_, i) => Math.max(0, ...series.map((s) => s.values[i])));
  const labelStep = Math.max(1, Math.ceil(n / X_LABELS));
  const selectedIdx = selected === null ? -1 : buckets.indexOf(selected);
  const tabStop = active ?? (selectedIdx >= 0 ? selectedIdx : n - 1);
  const center = (i: number) => `${((i + 0.5) / n) * 100}%`;
  const hovered = active !== null && active < n ? active : null;
  const tipRows = hovered === null ? [] : series.map((s) => ({ ...s, value: s.values[hovered] })).filter((s) => s.value > 0).sort((a, b) => b.value - a.value);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const next = { ArrowLeft: tabStop - 1, ArrowRight: tabStop + 1, Home: 0, End: n - 1 }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    e.currentTarget.querySelectorAll("button")[Math.min(n - 1, Math.max(0, next))]?.focus();
  };

  return (
    <div className="pt-5 pb-6 pl-12">
      <div className="relative h-60">
        {ticks.map((tick) => (
          <div key={tick} aria-hidden="true" className={cn("absolute inset-x-0 border-t", tick === 0 ? "border-border-default" : "border-border-subtle")} style={{ bottom: `${(tick / top) * 100}%` }}>
            <span className="absolute right-full mr-2.5 -translate-y-1/2 text-xs whitespace-nowrap text-stone-400 tabular-nums">{formatAxis(tick)}</span>
          </div>
        ))}

        <div role="group" aria-label={t.chartAria} className="absolute inset-0 flex" onKeyDown={onKeyDown} onPointerLeave={() => setActive(null)}>
          {buckets.map((b, i) => (
            <button
              key={b} type="button" tabIndex={i === tabStop ? 0 : -1}
              aria-pressed={b === selected} aria-disabled={totals[i] <= 0} aria-label={`${bucketLabel(b, true)} ${formatValue(totals[i])}`}
              onPointerEnter={() => setActive(i)} onFocus={() => setActive(i)} onBlur={() => setActive(null)}
              onClick={() => { if (totals[i] > 0) onSelect(b === selected ? null : b); }}
              className={cn("flex h-full min-w-0 flex-1 items-end justify-center rounded-sm px-px transition-colors", i === hovered && "bg-stone-900/5", totals[i] <= 0 && "!cursor-default")}
            >
              {totals[i] > 0 && (
                <span
                  className={cn("flex min-h-0.5 w-full max-w-6 flex-col-reverse gap-0.5 overflow-hidden rounded-t-sm transition-opacity duration-150", n <= 31 && "sm:w-3/4", selected !== null && b !== selected && "opacity-30")}
                  style={{ height: `${(totals[i] / top) * 100}%` }}
                >
                  {series.map((s) => s.values[i] / top >= MIN_SEGMENT || s.values[i] === largest[i]
                    ? <span key={s.key} className="min-h-0 basis-0" style={{ flexGrow: s.values[i], background: s.color }} />
                    : null)}
                </span>
              )}
            </button>
          ))}
        </div>

        {peak >= 0 && hovered === null && (
          <span aria-hidden="true" className="pointer-events-none absolute mb-1 -translate-x-1/2 text-xs font-medium text-stone-600 tabular-nums" style={{ left: center(peak), bottom: `${(max / top) * 100}%` }}>
            {formatValue(max)}
          </span>
        )}

        {buckets.map((b, i) => (n - 1 - i) % labelStep === 0 && (
          <span key={b} aria-hidden="true" className={cn("absolute top-full mt-2 text-xs whitespace-nowrap text-stone-400 tabular-nums", i < n - 1 && "-translate-x-1/2", ((n - 1 - i) / labelStep) % 2 === 1 && "hidden sm:inline")} style={i < n - 1 ? { left: center(i) } : { right: 0 }}>{bucketLabel(b)}</span>
        ))}

        {hovered !== null && (
          <div
            aria-hidden="true"
            className={cn("pointer-events-none absolute top-0 z-10 min-w-44 rounded-lg border border-border-default bg-white px-3 py-2 text-xs shadow-lg", hovered / n > 0.55 ? "-translate-x-full" : "")}
            style={{ left: hovered / n > 0.55 ? `calc(${(hovered / n) * 100}% - 0.5rem)` : `calc(${((hovered + 1) / n) * 100}% + 0.5rem)` }}
          >
            <div className="flex items-baseline justify-between gap-4">
              <span className="text-stone-500">{bucketLabel(buckets[hovered], true)}</span>
              <span className="font-semibold text-stone-900 tabular-nums">{totals[hovered] > 0 ? formatValue(totals[hovered]) : "—"}</span>
            </div>
            {tipRows.length > 0 && (
              <ul className="mt-1.5 space-y-1 border-t border-border-subtle pt-1.5">
                {tipRows.map((r) => (
                  <li key={r.key} className="flex items-center gap-2">
                    <span className="h-2 w-2 shrink-0 rounded-xs" style={{ background: r.color }} />
                    <span className="min-w-0 flex-1 truncate text-stone-600">{r.name}</span>
                    <span className="shrink-0 pl-3 text-stone-900 tabular-nums">{formatValue(r.value)}</span>
                  </li>
                ))}
              </ul>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
