import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { useT } from "../../i18n";
import { Tooltip } from "../ui";
import { getEffortDisplay } from "./engineDisplay";

export interface EffortSliderProps { efforts: string[]; value: string; onChange: (next: string) => void; disabled?: boolean; }

type RGB = [number, number, number];
type PaletteTuple = [RGB, RGB, RGB, RGB, RGB, string, string, string];

// 5-tier color evolution: Titanium Silver -> Arc Cryo-Cyan -> Zeno Cobalt-Indigo -> Amethyst Violet -> J.A.R.V.I.S. Gold
const PALETTE_DATA: PaletteTuple[] = [
  [[10, 13, 20], [16, 20, 30], [148, 163, 184], [203, 213, 225], [241, 245, 249], "linear-gradient(90deg, #94a3b8 0%, #cbd5e1 100%)", "0 0 8px rgba(148, 163, 184, 0.45)", "0 0 10px rgba(226, 232, 240, 0.85), 0 1px 4px rgba(0,0,0,0.45)"],
  [[7, 15, 28], [11, 24, 42], [56, 189, 248], [125, 211, 252], [224, 247, 255], "linear-gradient(90deg, #0ea5e9 0%, #38bdf8 60%, #7dd3fc 100%)", "0 0 10px rgba(56, 189, 248, 0.6)", "0 0 12px rgba(255,255,255,0.92), 0 0 18px rgba(56,189,248,0.65), 0 1px 4px rgba(0,0,0,0.45)"],
  [[9, 12, 28], [18, 17, 46], [99, 102, 241], [147, 165, 253], [232, 238, 255], "linear-gradient(90deg, #38bdf8 0%, #4f46e5 55%, #818cf8 100%)", "0 0 10px rgba(99, 102, 241, 0.65)", "0 0 13px rgba(255,255,255,0.92), 0 0 20px rgba(99,102,241,0.72), 0 1px 4px rgba(0,0,0,0.45)"],
  [[13, 9, 28], [25, 14, 48], [167, 139, 250], [216, 180, 254], [248, 240, 255], "linear-gradient(90deg, #38bdf8 0%, #6366f1 42%, #a78bfa 78%, #e9d5ff 100%)", "0 0 12px rgba(167, 139, 250, 0.7)", "0 0 14px rgba(255,255,255,0.95), 0 0 22px rgba(167,139,250,0.8), 0 1px 4px rgba(0,0,0,0.45)"],
  [[16, 12, 7], [26, 19, 9], [245, 158, 11], [253, 224, 71], [255, 251, 235], "linear-gradient(90deg, #38bdf8 0%, #818cf8 34%, #f59e0b 72%, #fef08a 100%)", "0 0 12px rgba(245, 158, 11, 0.72), 0 0 20px rgba(253, 224, 71, 0.45)", "0 0 16px rgba(255,255,255,0.98), 0 0 24px rgba(245,158,11,0.85), 0 1px 4px rgba(0,0,0,0.45)"],
];

const TIER_MAP: Record<string, number> = { low: 0, medium: 1, high: 2, xhigh: 3, max: 4, ultracode: 4, ultrathink: 4 };
const resolveTier = (effort: string, idx: number, total: number) =>
  !effort ? -1 : TIER_MAP[effort.toLowerCase()] ?? (total <= 1 ? 2 : Math.round((idx / (total - 1)) * 4));
const lerpRGB = (a: RGB, b: RGB, t: number): RGB => [Math.round(a[0] + (b[0] - a[0]) * t), Math.round(a[1] + (b[1] - a[1]) * t), Math.round(a[2] + (b[2] - a[2]) * t)];
const rgb = (c: RGB) => `rgb(${c[0]},${c[1]},${c[2]})`;
const rgba = (c: RGB, a: number | string) => `rgba(${c[0]},${c[1]},${c[2]},${a})`;

function samplePalette(smoothTier: number): [RGB, RGB, RGB, RGB, RGB] {
  const c = Math.max(0, Math.min(4, smoothTier)), lo = Math.floor(c), frac = c - lo;
  const pA = PALETTE_DATA[lo], pB = PALETTE_DATA[Math.min(4, lo + 1)];
  return [0, 1, 2, 3, 4].map((k) => lerpRGB(pA[k] as RGB, pB[k] as RGB, frac)) as [RGB, RGB, RGB, RGB, RGB];
}

const SPHERE_POINTS: ReadonlyArray<[number, number, number]> = Array.from({ length: 48 }, (_, i) => {
  const y = 1 - (i / 47) * 2, rad = Math.sqrt(Math.max(0, 1 - y * y)), theta = Math.PI * (3 - Math.sqrt(5)) * i;
  return [Math.cos(theta) * rad, y, Math.sin(theta) * rad];
});

function ZenoCoreCanvas({ tier, thumbNorm, hasSelection }: { tier: number; thumbNorm: number; hasSelection: boolean }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const targetRef = useRef({ tier: Math.max(0, tier), thumbNorm, hasSelection });
  targetRef.current = { tier: Math.max(0, tier), thumbNorm, hasSelection };
  const redrawRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current, ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return;
    const reduceMotion = typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    let rafId = 0, disposed = false, smoothTier = targetRef.current.tier, smoothThumb = targetRef.current.thumbNorm, phase = 2.6, lastNow = performance.now();

    const draw = (now: number, snap = false) => {
      if (disposed) return;
      const w = canvas.clientWidth, h = canvas.clientHeight;
      if (w <= 0 || h <= 0) return;
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      const [pw, ph] = [Math.round(w * dpr), Math.round(h * dpr)];
      if (canvas.width !== pw || canvas.height !== ph) { canvas.width = pw; canvas.height = ph; }

      const dt = Math.min(0.05, Math.max(0, (now - lastNow) * 0.001));
      lastNow = now;
      const tgt = targetRef.current;
      if (snap) { smoothTier = tgt.tier; smoothThumb = tgt.thumbNorm; }
      else { smoothTier += (tgt.tier - smoothTier) * 0.14; smoothThumb += (tgt.thumbNorm - smoothThumb) * 0.18; phase += dt * (0.42 + smoothTier * 0.24); }

      const [bgLeft, bgRight, primary, bright, core] = samplePalette(smoothTier);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

      const bgGrad = ctx.createLinearGradient(0, 0, w, h);
      bgGrad.addColorStop(0, rgb(bgLeft)); bgGrad.addColorStop(1, rgb(bgRight));
      ctx.fillStyle = bgGrad; ctx.fillRect(0, 0, w, h);

      const cx = smoothThumb * w, cy = 20, activeScale = tgt.hasSelection ? 1 : 0.45, energy = (0.34 + smoothTier * 0.22) * activeScale;
      const bloom = ctx.createRadialGradient(cx, cy, 1, cx, cy, 26 + smoothTier * 20);
      bloom.addColorStop(0, rgba(bright, (0.32 + smoothTier * 0.09) * activeScale));
      bloom.addColorStop(0.45, rgba(primary, (0.13 + smoothTier * 0.045) * activeScale));
      bloom.addColorStop(1, "rgba(0,0,0,0)");
      ctx.fillStyle = bloom; ctx.fillRect(0, 0, w, h);

      if (smoothTier > 1.2 && tgt.hasSelection) {
        const span = Math.min(w * 0.48, (smoothTier - 1.0) * 64);
        const hg = ctx.createLinearGradient(cx - span, cy, cx + span, cy);
        hg.addColorStop(0, rgba(primary, 0)); hg.addColorStop(0.5, rgba(bright, Math.min(0.3, (smoothTier - 1.2) * 0.11).toFixed(2))); hg.addColorStop(1, rgba(primary, 0));
        ctx.strokeStyle = hg; ctx.lineWidth = 0.85;
        ctx.beginPath(); ctx.moveTo(cx - span, cy); ctx.lineTo(cx + span, cy); ctx.stroke();
      }

      const ringCount = tgt.hasSelection ? Math.max(1, Math.round(1 + smoothTier * 0.55)) : 1;
      for (let k = 0; k < ringCount; k++) {
        ctx.save(); ctx.translate(cx, cy); ctx.rotate((k === 1 ? -1 : 1) * (0.22 + k * 0.15)); ctx.beginPath();
        if (k > 0) ctx.setLineDash([3, 4]);
        ctx.ellipse(0, 0, 15 + smoothTier * 3.4 + k * 14, 10.5 + smoothTier * 2.1 + k * 7, 0, 0, Math.PI * 2);
        ctx.strokeStyle = rgba(bright, ((0.32 - k * 0.07 + smoothTier * 0.06) * activeScale).toFixed(2));
        ctx.lineWidth = k === 0 ? 1.1 : 0.8; ctx.stroke(); ctx.restore();
      }

      const nodeCount = tgt.hasSelection ? Math.round(10 + smoothTier * 9.5) : 10, radius = 13.5 + smoothTier * 4.4;
      const rotX = 0.42 + Math.sin(phase * 0.65) * 0.22;
      const [cosY, sinY, cosX, sinX] = [Math.cos(phase), Math.sin(phase), Math.cos(rotX), Math.sin(rotX)];
      const proj = SPHERE_POINTS.slice(0, nodeCount).map(([ox, oy, oz]) => {
        const x1 = ox * cosY - oz * sinY, z1 = ox * sinY + oz * cosY;
        const y2 = oy * cosX - z1 * sinX, z2 = oy * sinX + z1 * cosX, scale = 1 / (2.5 - z2 * 0.75);
        return { x: cx + x1 * radius * 2.35 * scale, y: cy + y2 * radius * 1.95 * scale, z: z2 };
      });

      const linkDist = 17 + smoothTier * 2.8;
      ctx.lineWidth = 0.85;
      for (let i = 0; i < proj.length; i++) {
        for (let j = i + 1; j < proj.length; j++) {
          const d = Math.hypot(proj[i].x - proj[j].x, proj[i].y - proj[j].y);
          if (d < linkDist) {
            const a = (1 - d / linkDist) * ((proj[i].z + proj[j].z + 2) * 0.25) * (0.36 + smoothTier * 0.14) * activeScale;
            ctx.strokeStyle = rgba(bright, Math.min(0.88, a).toFixed(2));
            ctx.beginPath(); ctx.moveTo(proj[i].x, proj[i].y); ctx.lineTo(proj[j].x, proj[j].y); ctx.stroke();
          }
        }
      }

      for (const p of proj) {
        const depthAlpha = Math.max(0.18, (p.z + 1.2) * 0.45);
        ctx.fillStyle = p.z > 0.35 ? rgba(core, Math.min(1, depthAlpha * energy * 1.25).toFixed(2)) : rgba(primary, Math.min(0.88, depthAlpha * 0.88 * activeScale).toFixed(2));
        ctx.beginPath(); ctx.arc(p.x, p.y, 1.0 + Math.max(0, p.z) * 0.9, 0, Math.PI * 2); ctx.fill();
      }

      if (smoothTier >= 2.5 && tgt.hasSelection) {
        for (let s = 0, sparkN = Math.round((smoothTier - 2) * 6); s < sparkN; s++) {
          const prog = (phase * (0.55 + s * 0.06) + s * 0.37) % 1;
          ctx.fillStyle = rgba(core, (Math.sin(prog * Math.PI) * 0.85).toFixed(2));
          ctx.beginPath();
          ctx.arc(cx + (s % 2 === 0 ? 1 : -1) * (18 + prog * (56 + smoothTier * 18)), cy + Math.sin(s * 3.1 + prog * 5) * (8 + prog * 10), 1.2, 0, Math.PI * 2);
          ctx.fill();
        }
      }
    };

    const tick = (now: number) => { if (!disposed) { draw(now, reduceMotion); if (!reduceMotion) rafId = requestAnimationFrame(tick); } };
    redrawRef.current = reduceMotion ? () => draw(performance.now(), true) : null;
    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => draw(performance.now(), reduceMotion)) : null;
    ro?.observe(canvas);
    rafId = requestAnimationFrame(tick);
    return () => { disposed = true; redrawRef.current = null; cancelAnimationFrame(rafId); ro?.disconnect(); };
  }, []);

  useEffect(() => { redrawRef.current?.(); }, [tier, thumbNorm, hasSelection]);
  return <canvas ref={canvasRef} aria-hidden="true" className="pointer-events-none absolute inset-0 h-full w-full" />;
}

export function EffortSlider({ efforts, value, onChange, disabled }: EffortSliderProps) {
  const te = useT().ask.engine;
  const trackAreaRef = useRef<HTMLDivElement>(null);
  const [dragging, setDragging] = useState(false);
  const count = efforts.length;
  if (count === 0) return null;

  const activeIdx = value ? efforts.indexOf(value) : -1, hasSelection = activeIdx >= 0;
  const tier = resolveTier(value, activeIdx, count);
  const [, , , , , trackBg, trackGlow, thumbGlow] = PALETTE_DATA[Math.max(0, Math.min(4, tier < 0 ? 0 : tier))];
  const edgeInsetPct = (0.5 / count) * 100;
  const fillPct = hasSelection && count > 1 ? (activeIdx / (count - 1)) * 100 : hasSelection ? 100 : 0;
  const thumbNorm = hasSelection ? (activeIdx + 0.5) / count : 0.5;

  const indexFromClientX = (clientX: number) => {
    const rect = trackAreaRef.current?.getBoundingClientRect();
    return !rect || rect.width <= 0 ? 0 : Math.max(0, Math.min(count - 1, Math.round(((clientX - rect.left) / rect.width) * count - 0.5)));
  };
  const commit = (idx: number) => { if (!disabled && efforts[idx] && efforts[idx] !== value) onChange(efforts[idx]); };

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (disabled || e.button !== 0) return;
    e.preventDefault(); e.currentTarget.setPointerCapture(e.pointerId); setDragging(true); commit(indexFromClientX(e.clientX));
  };
  const onPointerUp = (e: PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    setDragging(false);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    const next = e.key === "ArrowRight" || e.key === "ArrowUp" ? (hasSelection ? Math.min(count - 1, activeIdx + 1) : 0)
      : e.key === "ArrowLeft" || e.key === "ArrowDown" ? (hasSelection ? Math.max(0, activeIdx - 1) : 0)
      : e.key === "Home" ? 0 : e.key === "End" ? count - 1 : null;
    if (next !== null) { e.preventDefault(); commit(next); }
  };

  return (
    <div className={`relative overflow-hidden rounded-[12px] bg-[#0a0d14] shadow-[inset_0_1px_0_rgba(255,255,255,0.1),0_2px_10px_rgba(0,0,0,0.22)] select-none ${disabled ? "opacity-60" : ""}`}>
      <ZenoCoreCanvas tier={tier} thumbNorm={thumbNorm} hasSelection={hasSelection} />
      <div className="relative z-10 px-1 pt-2.5 pb-2">
        <div
          ref={trackAreaRef} role="slider" tabIndex={disabled ? -1 : 0} aria-label={te.effortAria}
          aria-valuemin={0} aria-valuemax={count - 1} aria-valuenow={hasSelection ? activeIdx : undefined}
          aria-valuetext={hasSelection ? getEffortDisplay(value).label : te.default}
          onPointerDown={onPointerDown} onPointerMove={(e) => { if (dragging && !disabled) commit(indexFromClientX(e.clientX)); }}
          onPointerUp={onPointerUp} onPointerCancel={onPointerUp} onKeyDown={onKeyDown}
          className={`relative h-5 touch-none outline-none focus-visible:rounded-md focus-visible:ring-2 focus-visible:ring-sky-400/70 ${disabled ? "cursor-default" : dragging ? "cursor-grabbing" : "cursor-pointer"}`}
        >
          <div className="pointer-events-none absolute top-1/2 h-[2.5px] -translate-y-1/2 rounded-full bg-white/18" style={{ left: `${edgeInsetPct}%`, right: `${edgeInsetPct}%` }}>
            {hasSelection && <div className={`h-full rounded-full ${dragging ? "" : "transition-[width] duration-200 ease-out"}`} style={{ width: `${fillPct}%`, background: trackBg, boxShadow: trackGlow }} />}
            {efforts.map((id, i) => {
              const pct = count > 1 ? (i / (count - 1)) * 100 : 50;
              return (
                <span key={id} style={{ left: `${pct}%` }} className={`absolute top-1/2 -translate-x-1/2 -translate-y-1/2 rounded-full transition-all duration-150 ${hasSelection && i === activeIdx ? "size-0 opacity-0" : hasSelection && i <= activeIdx ? "size-[5.5px] bg-white/90 shadow-[0_0_6px_rgba(255,255,255,0.75)]" : "size-[4.5px] bg-white/36"}`} />
              );
            })}
            {hasSelection && <span style={{ left: `${fillPct}%`, boxShadow: thumbGlow }} className={`absolute top-1/2 size-[14px] -translate-x-1/2 -translate-y-1/2 rounded-full bg-white ${dragging ? "scale-110" : "transition-[left,transform] duration-200 ease-out"}`} />}
          </div>
        </div>
        <div className="mt-1 grid items-center" style={{ gridTemplateColumns: `repeat(${count}, minmax(0, 1fr))` }}>
          {efforts.map((id, i) => {
            const info = getEffortDisplay(id), dense = count > 5;
            return (
              <Tooltip key={id} content={te.effortLabel(info.label, info.zh)}>
              <button type="button" disabled={disabled} onClick={() => commit(i)} aria-label={te.effortLabel(info.label, info.zh)} className="flex min-w-0 items-center justify-center focus-visible:outline-none">
                <span className={`inline-flex items-center justify-center truncate rounded-full leading-none transition-all duration-150 [text-shadow:0_1px_4px_rgba(0,0,0,0.75)] ${dense ? "min-w-0 px-1.5 py-[3px] text-2xs" : "min-w-[50px] px-2.5 py-[3.5px] text-xs"} ${hasSelection && i === activeIdx ? "bg-white/[0.15] font-semibold text-white ring-1 ring-white/[0.24] backdrop-blur-[4px]" : "font-normal text-white/65 hover:text-white"}`}>
                  {dense ? (info.shortLabel ?? info.label) : info.label}
                </span>
              </button>
              </Tooltip>
            );
          })}
        </div>
      </div>
    </div>
  );
}
