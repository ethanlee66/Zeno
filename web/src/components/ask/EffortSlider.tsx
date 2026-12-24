import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { motion, useMotionValue, useReducedMotion } from "motion/react";
import { useT } from "../../i18n";
import { EffortLens } from "./EffortLens";
import { effortDepth, getEffortDisplay } from "./engineDisplay";

export interface EffortSliderProps {
  label: string;
  efforts: string[];
  /** Effort in use, explicit or inherited; "" when the engine decides. */
  value: string;
  onChange: (next: string) => void;
  /** "" is a choice of its own: the dial then keeps a default slot before the first level. */
  allowDefault?: boolean;
  disabled?: boolean;
}

const LENS_SIZE = 72;
/** Distance between two engraved levels on the dial, in px. */
const STEP = 70;
const MINOR_TICKS = 5;
/** Pointer travel below this, in px, is a click rather than a turn. */
const CLICK_SLOP = 4;
/** Slot left of the first level: the engine decides. */
const UNSET = -1;
const TURN = { type: "spring", stiffness: 260, damping: 24 } as const;
const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/** Reasoning effort as a lens: turning the engraved dial opens the aperture further onto the core. */
export function EffortSlider({ label, efforts, value, onChange, allowDefault, disabled }: EffortSliderProps) {
  const t = useT();
  const te = t.ask.engine;
  const still = useReducedMotion();
  const grabRef = useRef({ x: 0, from: 0 });
  /** Fractional position while the dial is held; it settles on a level on release. */
  const [heldAt, setHeldAt] = useState<number | null>(null);
  const held = heldAt !== null;
  const pointerX = useMotionValue(0), pointerY = useMotionValue(0);
  const count = efforts.length;
  if (count === 0) return null;

  const activeIdx = value ? efforts.indexOf(value) : UNSET;
  const position = heldAt ?? activeIdx;
  const shownIdx = Math.round(position);
  const firstSlot = allowDefault ? UNSET : Math.min(activeIdx, 0);
  /** Lowest slot that can be picked. */
  const minSlot = allowDefault ? UNSET : 0;
  const marks = efforts.map((id, slot) => ({ slot, text: getEffortDisplay(id).label }));
  if (firstSlot === UNSET) marks.unshift({ slot: UNSET, text: te.default });
  const turn = held || still ? { duration: 0 } : TURN;
  const depthAt = (at: number) => {
    const lo = Math.floor(at), from = effortDepth(efforts[lo] ?? "");
    return from + (effortDepth(efforts[Math.min(count - 1, lo + 1)]) - from) * (at - lo);
  };
  const commit = (slot: number) => {
    if (disabled || slot < minSlot || slot === activeIdx) return;
    onChange(slot === UNSET ? "" : efforts[slot]);
  };

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (disabled || e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    grabRef.current = { x: e.clientX, from: activeIdx };
    setHeldAt(activeIdx);
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!held) return;
    const { x, from } = grabRef.current;
    setHeldAt(clamp(from - (e.clientX - x) / STEP, firstSlot, count - 1));
  };
  const onPointerUp = (e: PointerEvent<HTMLDivElement>) => {
    if (!held) return;
    const { x, from } = grabRef.current;
    setHeldAt(null);
    if (Math.abs(e.clientX - x) >= CLICK_SLOP) { commit(shownIdx); return; }
    // A click picks the level under the pointer; the middle one is already set.
    const rect = e.currentTarget.getBoundingClientRect();
    const slots = Math.round((e.clientX - rect.left - rect.width / 2) / STEP);
    if (slots !== 0) commit(clamp(from + slots, minSlot, count - 1));
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    const next = e.key === "ArrowRight" || e.key === "ArrowUp" ? Math.min(count - 1, activeIdx + 1)
      : e.key === "ArrowLeft" || e.key === "ArrowDown" ? Math.max(minSlot, activeIdx - 1)
      : e.key === "Home" ? minSlot : e.key === "End" ? count - 1 : null;
    if (next !== null) { e.preventDefault(); commit(next); }
  };

  return (
    <div
      className={`flex items-center gap-2 py-1 pr-3 pl-2 select-none ${disabled ? "opacity-50" : ""}`}
      onPointerMove={(e) => {
        const r = e.currentTarget.getBoundingClientRect();
        pointerX.set(((e.clientX - r.left) / r.width) * 2 - 1);
        pointerY.set(1 - ((e.clientY - r.top) / r.height) * 2);
      }}
      onPointerLeave={() => { pointerX.set(0); pointerY.set(0); }}
    >
      {/* A pointer shortcut to the next level; keyboard and screen readers use the slider. */}
      <button type="button" tabIndex={-1} aria-hidden="true" disabled={disabled} onClick={() => commit((activeIdx + 1) % count)} className={`shrink-0 rounded-full ${disabled ? "" : "cursor-pointer"}`}>
        <EffortLens
          size={LENS_SIZE} depth={depthAt(position)} index={position < 0 ? null : position} count={count}
          pointerX={pointerX} pointerY={pointerY} fallbackEffort={value}
        />
      </button>

      <div
        role="slider" tabIndex={disabled ? -1 : 0} aria-label={label} aria-disabled={disabled || undefined}
        aria-valuemin={0} aria-valuemax={count - 1} aria-valuenow={activeIdx >= 0 ? activeIdx : undefined}
        aria-valuetext={activeIdx >= 0 ? te.effortLabel(getEffortDisplay(value).label, getEffortDisplay(value).zh) : te.default}
        onPointerDown={onPointerDown} onPointerMove={onPointerMove} onPointerUp={onPointerUp} onPointerCancel={() => setHeldAt(null)}
        onKeyDown={onKeyDown}
        className={`zeno-effort-dial h-9 min-w-0 flex-1 touch-none rounded-lg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/40 ${disabled ? "cursor-default" : held ? "cursor-grabbing" : "cursor-grab"}`}
      >
        <motion.div
          aria-hidden="true" className="zeno-effort-knurl" initial={false}
          animate={{ backgroundPositionX: -position * STEP }} transition={turn}
        />
        <div aria-hidden="true" className="zeno-effort-scale">
          <motion.div className="absolute inset-y-0 left-1/2" initial={false} animate={{ x: -position * STEP }} transition={turn}>
            {Array.from({ length: (count - 1 - firstSlot) * MINOR_TICKS + 1 }, (_, i) => (
              <span key={i} data-major={i % MINOR_TICKS === 0 || undefined} className="zeno-effort-tick" style={{ left: (firstSlot + i / MINOR_TICKS) * STEP }} />
            ))}
            {marks.map(({ slot, text }) => (
              <span key={slot} data-active={slot === shownIdx || undefined} className="zeno-effort-mark text-xs font-semibold" style={{ left: slot * STEP, width: STEP }}>{text}</span>
            ))}
          </motion.div>
        </div>
      </div>
    </div>
  );
}
