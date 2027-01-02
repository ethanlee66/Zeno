import { useT } from "../../i18n";
import { formatCompact } from "../../i18n/format";
import type { ContextUsage } from "../../types";
import { Tooltip } from "../ui";

const RING_R = 5;
const RING_C = 2 * Math.PI * RING_R;

/** Compact hairline context-window occupancy indicator shown next to the engine picker when the engine reports it and how much fits. */
export function ContextUsagePill({ usage }: { usage?: ContextUsage }) {
  const t = useT().ask.contextUsage;
  if (!usage || usage.max_tokens <= 0) return null;
  const pct = Math.max(0, Math.min(100, Math.round(usage.percentage)));
  const offset = RING_C * (1 - pct / 100);
  const tone = pct >= 90 ? "text-rose-600" : pct >= 75 ? "text-amber-600" : "text-ink-3";
  const stroke = pct >= 90 ? "stroke-rose-600" : pct >= 75 ? "stroke-amber-600" : "stroke-stone-500";
  const lines = [
    t.detail(formatCompact(usage.total_tokens), formatCompact(usage.max_tokens), pct),
    ...(usage.auto_compact_threshold ? [t.autoCompact(formatCompact(usage.auto_compact_threshold))] : []),
  ];

  return (
    <Tooltip
      content={
        <span className="flex flex-col gap-0.5 text-xs tabular-nums">
          {lines.map((line) => <span key={line}>{line}</span>)}
        </span>
      }
    >
      <span
        aria-label={t.label(pct)}
        className={`inline-flex cursor-default items-center gap-1 rounded-full border border-line px-2 py-0.5 text-2xs font-medium tabular-nums ${tone}`}
      >
        <svg viewBox="0 0 14 14" className="size-3 -rotate-90 shrink-0" aria-hidden="true">
          <circle cx="7" cy="7" r={RING_R} fill="none" strokeWidth="1.75" className="stroke-stone-200" />
          <circle
            cx="7" cy="7" r={RING_R} fill="none" strokeWidth="1.75" strokeLinecap="round"
            strokeDasharray={RING_C} strokeDashoffset={offset} className={stroke}
          />
        </svg>
        <span>{pct}%</span>
      </span>
    </Tooltip>
  );
}
