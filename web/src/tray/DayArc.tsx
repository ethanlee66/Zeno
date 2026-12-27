import { useId, useRef, type Ref } from "react";
import { useT } from "../i18n";
import type { DueItem } from "./types";
import { ARC, arcPoint, CRESCENT_PATH, dayFraction, hourOf, type ArcTick } from "./arcGeometry";

const ROLL_STEPS = 14;
const at = ({ x, y }: { x: number; y: number }) => `translate(${x.toFixed(2)}px, ${y.toFixed(2)}px)`;

/** Rolls the orb along the crescent from the morning to `to`, once per opening. */
function rollTo(to: number): Ref<SVGGElement> {
  return (el) => {
    if (!el || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const from = dayFraction(0);
    const frames = Array.from({ length: ROLL_STEPS + 1 }, (_, i) => ({ transform: at(arcPoint(from + ((to - from) * i) / ROLL_STEPS, ARC.orb)) }));
    el.animate(frames, { duration: 900, easing: "cubic-bezier(0.22, 1, 0.36, 1)" });
  };
}

/** Today as the crescent of the logo: the orb sits at the present hour, the dots are to-dos due at a time. */
export function DayArc({ now, ticks, marked, happy, shown, hops, eyes, onMark, onOpen }: {
  now: Date; ticks: ArcTick[]; marked: DueItem | null; happy: boolean;
  /** Changes with every opening: the orb rolls in again. */
  shown: number;
  /** Changes with every item answered: the orb hops. */
  hops: number;
  eyes: Ref<SVGGElement>;
  onMark: (item: DueItem | null) => void; onOpen: (item: DueItem) => void;
}) {
  const t = useT().tray;
  const id = useId();
  const here = dayFraction(hourOf(now));
  // The roll belongs to an opening, not to every minute that passes while the panel is open.
  const roll = useRef<{ shown: number; ref: Ref<SVGGElement> } | null>(null);
  if (roll.current?.shown !== shown) roll.current = { shown, ref: rollTo(here) };

  return (
    <svg viewBox={`0 0 ${ARC.width} ${ARC.height}`} className="-mx-4 -mt-2 block h-20 w-[324px] max-w-none overflow-visible">
      <defs>
        <linearGradient id={`${id}l`} gradientUnits="userSpaceOnUse" x1={ARC.x} x2={ARC.x + ARC.span} y1="0" y2="0">
          <stop offset="0" stopColor="#fff" stopOpacity="0.55" /><stop offset={here} stopColor="#fff" />
          <stop offset={here} stopColor="#fff" stopOpacity="0.42" /><stop offset="1" stopColor="#fff" stopOpacity="0.3" />
        </linearGradient>
        <radialGradient id={`${id}o`} cx="0.42" cy="0.3" r="0.78">
          <stop offset="0" stopColor="#fff" /><stop offset="0.6" stopColor="var(--logo-orb-1)" />
          <stop offset="0.86" stopColor="var(--logo-orb-3)" /><stop offset="1" stopColor="var(--logo-orb-4)" />
        </radialGradient>
        <radialGradient id={`${id}g`}>
          <stop offset="0" stopColor="var(--logo-glow-start)" stopOpacity="0.55" /><stop offset="1" stopColor="var(--logo-glow-start)" stopOpacity="0" />
        </radialGradient>
      </defs>
      <path d={CRESCENT_PATH} fill={`url(#${id}l)`} />
      {ticks.map(({ item, time, fraction }) => {
        const p = arcPoint(fraction);
        return (
          <g
            key={`${time}${item.title}`} className="tray-tick cursor-pointer" data-on={item === marked} transform={`translate(${p.x} ${p.y + 1.5})`}
            role="button" tabIndex={0} aria-label={t.dueTick(time, item.title)}
            onPointerEnter={() => onMark(item)} onPointerLeave={() => onMark(null)} onFocus={() => onMark(item)} onBlur={() => onMark(null)}
            onClick={() => onOpen(item)} onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") onOpen(item); }}
          >
            <circle r="13" fill="transparent" /><circle className="tray-halo" r="9" fill="#fff" />
            <circle r="4.5" fill={item.overdue ? "color-mix(in srgb, var(--logo-bg-end), #000 45%)" : "#fff"} stroke="#fff" strokeWidth="1.6" />
          </g>
        );
      })}
      <g key={shown} ref={roll.current.ref} style={{ transform: at(arcPoint(here, ARC.orb + 0.5)) }} className="pointer-events-none" aria-hidden="true">
        <circle r="34" fill={`url(#${id}g)`} />
        <g key={hops} className={hops ? "tray-hop" : undefined}>
          <circle r={ARC.orb} fill={`url(#${id}o)`} />
          <g ref={eyes} className="tray-eyes">
            {happy ? (
              <path d="M-8 1q3-5 6 0M2.5-.5q3-5 6 0" fill="none" stroke="var(--logo-eye-1)" strokeWidth="2.6" strokeLinecap="round" />
            ) : (
              <g fill="var(--logo-eye-1)">
                <rect x="-6.3" y="-6" width="4.6" height="11" rx="2.3" transform="rotate(-14)" />
                <rect x="2.2" y="-6" width="4.3" height="10.4" rx="2.15" transform="rotate(-14)" />
              </g>
            )}
          </g>
        </g>
      </g>
    </svg>
  );
}
