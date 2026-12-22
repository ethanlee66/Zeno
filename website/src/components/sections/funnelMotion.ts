import { clamp01, lerp, ramp } from "../../utils/ease";

export interface Point {
  x: number;
  y: number;
}

/** Pixel geometry of the field, re-measured whenever its size or the copy changes. */
export interface FieldGeometry {
  width: number;
  height: number;
  chips: Array<{
    width: number;
    height: number;
    /** Offset of the chip that puts its icon exactly on the matching list row icon. */
    row: Point | null;
  }>;
}

export interface Pose extends Point {
  rotate: number;
  opacity: number;
}

interface Resting {
  /** Fractions of the free space left after subtracting the chip size. */
  fx: number;
  fy: number;
  rotate: number;
}

const WIDE_PILE: Resting[] = [
  { fx: 0.04, fy: 0.05, rotate: -5 },
  { fx: 0.8, fy: 0, rotate: 4 },
  { fx: 0.17, fy: 0.25, rotate: 6 },
  { fx: 0.95, fy: 0.22, rotate: -4 },
  { fx: 0, fy: 0.48, rotate: -7 },
  { fx: 0.74, fy: 0.45, rotate: 3 },
  { fx: 0.22, fy: 0.7, rotate: 5 },
  { fx: 1, fy: 0.68, rotate: -6 },
  { fx: 0.05, fy: 0.94, rotate: -3 },
  { fx: 0.84, fy: 0.93, rotate: 6 },
];

const NARROW_PILE: Resting[] = [
  { fx: 0.05, fy: 0, rotate: -3 },
  { fx: 0.9, fy: 0.11, rotate: -2 },
  { fx: 0.2, fy: 0.22, rotate: 2 },
  { fx: 1, fy: 0.33, rotate: 3 },
  { fx: 0, fy: 0.44, rotate: 2 },
  { fx: 0.75, fy: 0.55, rotate: -3 },
  { fx: 0.12, fy: 0.66, rotate: -3 },
  { fx: 0.95, fy: 0.77, rotate: 2 },
  { fx: 0.08, fy: 0.88, rotate: 3 },
  { fx: 0.8, fy: 1, rotate: -2 },
];

/** Below this width two chips no longer fit side by side. */
const WIDE_FIELD_MIN = 520;

const ARRIVE_LENGTH = 0.07;
const FALL_LENGTH = 0.1;

/** The first few chips are already there when the stage scrolls into view. */
const ARRIVE_FROM = -0.2;

const arriveStart = (index: number, total: number) =>
  lerp(ARRIVE_FROM, 0.3 - ARRIVE_LENGTH, index / Math.max(1, total - 1));

const fallStart = (order: number, total: number) =>
  0.35 + (order / Math.max(1, total - 1)) * (0.3 - FALL_LENGTH);

/** Chips counted at `progress`: arrived ones minus the muted ones that already let go. */
export function countSignals(progress: number, total: number, mutedTotal: number): number {
  let count = 0;
  for (let i = 0; i < total; i += 1) {
    if (progress >= arriveStart(i, total) + ARRIVE_LENGTH / 2) count += 1;
  }
  for (let i = 0; i < mutedTotal; i += 1) {
    if (progress >= fallStart(i, mutedTotal) + FALL_LENGTH / 2) count -= 1;
  }
  return count;
}

export function chipPose(
  progress: number,
  index: number,
  /** Turn in which a muted chip falls, or -1 for a kept one. */
  mutedOrder: number,
  mutedTotal: number,
  field: FieldGeometry
): Pose {
  const chip = field.chips[index];
  const pile = field.width >= WIDE_FIELD_MIN ? WIDE_PILE : NARROW_PILE;
  const rest = pile[index % pile.length];
  const restX = rest.fx * Math.max(0, field.width - chip.width);
  const restY = rest.fy * Math.max(0, field.height - chip.height);

  const start = arriveStart(index, field.chips.length);
  const arrive = ramp(progress, start, start + ARRIVE_LENGTH);
  const pose: Pose = {
    x: restX + (1 - arrive) * 180,
    y: restY,
    rotate: rest.rotate,
    opacity: arrive,
  };

  if (mutedOrder >= 0) {
    const fall = clamp01((progress - fallStart(mutedOrder, mutedTotal)) / FALL_LENGTH);
    pose.y += fall * fall * field.height * 0.45;
    pose.rotate += Math.sign(rest.rotate) * fall * 12;
    pose.opacity *= 1 - ramp(fall, 0.35, 1);
  } else if (chip.row) {
    const glide = ramp(progress, 0.65, 0.8);
    pose.x = lerp(pose.x, chip.row.x, glide);
    pose.y = lerp(pose.y, chip.row.y, glide);
    pose.rotate *= 1 - glide;
    pose.opacity *= 1 - ramp(progress, 0.79, 0.84);
  }
  return pose;
}

export const rowOpacity = (progress: number, index: number) =>
  ramp(progress, 0.82 + index * 0.008, 0.865 + index * 0.008);
