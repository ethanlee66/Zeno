import { useEffect, useMemo, useRef, useState, type PointerEvent } from "react";
import { AnimatePresence, motion } from "motion/react";
import { useT } from "../../i18n";
import { FAST_EASE, SPRING_SNAPPY } from "../../utils/motion";
import { bucketLabel } from "./usageFormat";

export interface UsageChartSeries { key: string; name: string; color: string; values: number[]; }
interface UsageAreaChartProps {
  buckets: string[]; series: UsageChartSeries[]; formatValue: (v: number) => string;
  formatAxis: (v: number) => string; integer?: boolean; height?: number;
}

const PAD = { top: 8, right: 8, bottom: 26, left: 52 };
const CROSSHAIR_SPRING = { type: "spring" as const, stiffness: 620, damping: 42, mass: 0.7 };

function niceTicks(max: number, integer: boolean): number[] {
  const top = max > 0 ? max : 1, raw = top / 4, mag = 10 ** Math.floor(Math.log10(raw)), norm = raw / mag;
  let step = ([1, 2, 2.5, 5].find((c) => norm <= c) ?? 10) * mag;
  if (integer) step = Math.max(1, Math.ceil(step));
  return Array.from({ length: Math.max(1, Math.ceil(top / step - 1e-9)) + 1 }, (_, i) => i * step);
}

function monotonePath(pts: Array<[number, number]>): string {
  const n = pts.length;
  if (n === 0) return "";
  if (n === 1) return `M${pts[0][0]},${pts[0][1]}`;
  const dx = Array.from({ length: n - 1 }, (_, i) => pts[i + 1][0] - pts[i][0]);
  const s = dx.map((d, i) => (d === 0 ? 0 : (pts[i + 1][1] - pts[i][1]) / d));
  const t: number[] = [s[0]];
  for (let i = 1; i < n - 1; i++) t[i] = s[i - 1] * s[i] <= 0 ? 0 : (3 * (dx[i - 1] + dx[i])) / ((2 * dx[i] + dx[i - 1]) / s[i - 1] + (dx[i] + 2 * dx[i - 1]) / s[i]);
  t[n - 1] = s[n - 2];
  return pts.slice(0, -1).reduce((d, [x0, y0], i) => {
    const [x1, y1] = pts[i + 1], h = dx[i] / 3;
    return `${d}C${x0 + h},${y0 + t[i] * h},${x1 - h},${y1 - t[i + 1] * h},${x1},${y1}`;
  }, `M${pts[0][0]},${pts[0][1]}`);
}

export function UsageAreaChart({ buckets, series, formatValue, formatAxis, integer = false, height = 280 }: UsageAreaChartProps) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const t = useT().usage;
  const [width, setWidth] = useState(0);
  const [hover, setHover] = useState<number | null>(null);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const update = () => setWidth(el.clientWidth);
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const n = buckets.length, plotW = Math.max(0, width - PAD.left - PAD.right), plotH = height - PAD.top - PAD.bottom;
  const max = useMemo(() => Math.max(0, ...series.flatMap((s) => s.values)), [series]);
  const ticks = useMemo(() => niceTicks(max, integer), [max, integer]);
  const top = ticks[ticks.length - 1] || 1;
  const xAt = (i: number) => (n <= 1 ? PAD.left + plotW / 2 : PAD.left + (i * plotW) / (n - 1));
  const yAt = (v: number) => PAD.top + plotH * (1 - v / top);
  const baseline = yAt(0);

  const paths = series.map((s) => {
    const pts = s.values.map((v, i): [number, number] => [xAt(i), yAt(v)]), line = monotonePath(pts);
    return { key: s.key, color: s.color, line, area: pts.length > 1 ? `${line}L${pts[pts.length - 1][0]},${baseline}L${pts[0][0]},${baseline}Z` : "" };
  });

  const xLabels = useMemo(() => {
    if (n === 0) return [];
    const idx = Array.from(new Set([0, Math.floor((n - 1) / 2), n - 1]));
    return idx.map((i, k) => ({ i, anchor: (idx.length === 1 ? "middle" : k === 0 ? "start" : k === idx.length - 1 ? "end" : "middle") as "start" | "middle" | "end" }));
  }, [n]);

  const onMove = (e: PointerEvent<SVGSVGElement>) => {
    if (n === 0 || plotW <= 0) return;
    const px = e.clientX - e.currentTarget.getBoundingClientRect().left;
    setHover(Math.min(n - 1, Math.max(0, n <= 1 ? 0 : Math.round(((px - PAD.left) / plotW) * (n - 1)))));
  };

  const hoverRows = hover === null ? [] : series.map((s) => ({ key: s.key, name: s.name, color: s.color, value: s.values[hover] ?? 0 })).sort((a, b) => b.value - a.value);
  const hoverX = hover === null ? 0 : xAt(hover);
  const revealKey = `${buckets[0] ?? ""}:${n}:${integer ? "i" : "f"}:${series.map((s) => s.key).join(",")}`;

  return (
    <div ref={wrapRef} className="relative w-full" style={{ height }}>
      {width > 0 && (
        <svg width={width} height={height} className="block touch-none select-none" onPointerMove={onMove} onPointerLeave={() => setHover(null)} role="img" aria-label={t.chartAria}>
          {ticks.map((t) => (
            <g key={t}>
              <line x1={PAD.left} x2={PAD.left + plotW} y1={yAt(t)} y2={yAt(t)} className={t === 0 ? "stroke-stone-300" : "stroke-stone-200"} strokeWidth={1} />
              <text x={PAD.left - 8} y={yAt(t)} textAnchor="end" dominantBaseline="middle" className="fill-stone-400 text-xs tabular-nums">{formatAxis(t)}</text>
            </g>
          ))}
          {xLabels.map(({ i, anchor }) => <text key={i} x={xAt(i)} y={height - 6} textAnchor={anchor} className="fill-stone-400 text-xs tabular-nums">{bucketLabel(buckets[i])}</text>)}
          <g key={revealKey} className="zeno-chart-reveal">
            {paths.map((p) => p.area ? <path key={`a-${p.key}`} d={p.area} fill={p.color} fillOpacity={0.1} /> : null)}
            {paths.map((p) => <path key={`l-${p.key}`} d={p.line} fill="none" stroke={p.color} strokeWidth={1.75} strokeLinejoin="round" strokeLinecap="round" />)}
            {n === 1 && series.map((s) => <circle key={`p-${s.key}`} cx={xAt(0)} cy={yAt(s.values[0] ?? 0)} r={3} fill={s.color} />)}
          </g>
          {hover !== null && (
            <motion.g initial={false} animate={{ x: hoverX }} transition={CROSSHAIR_SPRING} pointerEvents="none">
              <line x1={0} x2={0} y1={PAD.top} y2={baseline} className="stroke-stone-400" strokeWidth={1} strokeDasharray="3 3" />
              {series.map((s) => (
                <motion.circle
                  key={`h-${s.key}`}
                  cx={0}
                  initial={false}
                  animate={{ cy: yAt(s.values[hover] ?? 0) }}
                  transition={SPRING_SNAPPY}
                  r={3.25}
                  fill="var(--surface-card)"
                  stroke={s.color}
                  strokeWidth={1.75}
                />
              ))}
            </motion.g>
          )}
        </svg>
      )}
      <AnimatePresence>
        {hover !== null && hoverRows.length > 0 && (
          <motion.div
            initial={{ opacity: 0, scale: 0.96 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={{ opacity: 0, scale: 0.96 }}
            transition={FAST_EASE}
            className="pointer-events-none absolute top-2 z-10 min-w-40 rounded-lg border border-stone-200 bg-white/95 px-2.5 py-2 text-xs shadow-lg backdrop-blur-xs transition-[left,transform] duration-150 ease-out motion-reduce:transition-none"
            style={{ left: hoverX, transform: hoverX > width * 0.6 ? "translateX(calc(-100% - 12px))" : "translateX(12px)" }}
          >
            <div className="mb-1 font-medium text-stone-900">{bucketLabel(buckets[hover], true)}</div>
            <ul className="space-y-0.5">
              {hoverRows.map((r) => (
                <li key={r.key} className="flex items-center gap-2">
                  <span className="h-1.5 w-1.5 shrink-0 rounded-full" style={{ background: r.color }} />
                  <span className="min-w-0 flex-1 truncate text-stone-600">{r.name}</span>
                  <span className="shrink-0 font-medium text-stone-900 tabular-nums">{formatValue(r.value)}</span>
                </li>
              ))}
            </ul>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
