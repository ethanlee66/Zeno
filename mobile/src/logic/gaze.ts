import { eyePlace, type EyePlace, type Look } from "../logo/logoEyes.ts";
import type { LogoStyle } from "../logo/logoStyle.ts";

/** Where Zeno looks; the numbers are those of the console's logo. */

export interface Pose {
  /** Places on a body of the radius `BODY` around 0 0. */
  eyes: readonly [EyePlace, EyePlace];
}

export const pose = (yaw: number, pitch: number, roll: number): Pose => {
  const look: Look = { yaw, pitch, roll };
  return { eyes: [eyePlace(-1, look), eyePlace(1, look)] };
};

export const REST = pose(0.44, -0.24, -0.34);
export const SMILE = pose(0.18, -0.12, -0.2);
export const WINK = pose(0.24, -0.1, -0.18);
export const CURIOUS = [pose(-0.45, -0.1, 0.2), pose(0.56, -0.18, -0.32)] as const;
export const GLANCES = [
  pose(0.58, -0.02, -0.24),
  pose(0.14, 0.24, -0.1),
  pose(-0.24, -0.18, 0.16),
  pose(0.46, -0.26, -0.34),
] as const;

const within = (v: number, most: number) => Math.min(most, Math.max(-most, v));
/** At work it watches the line being written: a few places along it, in order, and back to the start. */
export function watching({ line, bot }: Pick<LogoStyle, "line" | "bot">): Pose[] {
  return [0.2, 0.55, 0.95, 0].map((share) => {
    const [x, y] = line.points[Math.round(share * (line.points.length - 1))] ?? [50, 50];
    return pose(within((x - bot.x) / 60, 0.62), within((y - bot.y) / 75, 0.44), within((bot.x - x) / 260, 0.2));
  });
}
