/** Geometry of the day line: a crescent like the one in the logo, from 8:00 on the left to 22:00 on the right. */
import type { DueItem } from "./types";

export const ARC = { width: 324, height: 80, x: 22, span: 280, y: 42, sag: 52, thickness: 13, orb: 17 } as const;
const FROM_HOUR = 8, TO_HOUR = 22;

export interface ArcPoint { x: number; y: number }

/** 0..1 along the day; earlier and later hours stay just inside the tips. */
export function dayFraction(hour: number): number {
  return Math.min(0.96, Math.max(0.04, (hour - FROM_HOUR) / (TO_HOUR - FROM_HOUR)));
}

/** A point of the upper edge, moved off it by `lift` at a right angle. */
export function arcPoint(fraction: number, lift = 0): ArcPoint {
  const slope = (2 * (1 - 2 * fraction) * ARC.sag) / ARC.span, len = Math.hypot(1, slope);
  return {
    x: ARC.x + ARC.span * fraction + (slope / len) * lift,
    y: ARC.y + 2 * fraction * (1 - fraction) * ARC.sag - lift / len,
  };
}

const { x, y, span, sag, thickness } = ARC;
export const CRESCENT_PATH =
  `M${x} ${y}Q${x + span / 2} ${y + sag} ${x + span} ${y}Q${x + span / 2} ${y + sag + thickness} ${x} ${y}Z`;

export const hourOf = (d: Date): number => d.getHours() + d.getMinutes() / 60;

export interface ArcTick { item: DueItem; time: string; fraction: number }

export function arcTicks(due: DueItem[]): ArcTick[] {
  return due.flatMap((item) => {
    if (!item.time) return [];
    const [h, m] = item.time.split(":").map(Number);
    return [{ item, time: item.time, fraction: dayFraction(h + m / 60) }];
  }).sort((a, b) => a.time.localeCompare(b.time));
}
