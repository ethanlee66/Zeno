import { eyePlace, type EyePlace, type Look } from "../logo/logoEyes.ts";
import { mechaHeadPose, type MechaHeadPose } from "../logo/logoMaterials.ts";
import type { LogoPersonality, LogoStyle } from "../logo/logoStyle.ts";

/** Where Zeno looks; the numbers are those of the console's logo. */

export interface Pose {
  /** Places on a body of the radius `BODY` around 0 0. */
  eyes: readonly [EyePlace, EyePlace];
  /** 3D faceplate projection for the mecha helmet so mask and eyes turn together. */
  head: MechaHeadPose;
  /** Optional eye tilt modifier (positive = worried `/ \`, negative = tsundere `\ /`). */
  worry?: number;
}

export const pose = (yaw: number, pitch: number, roll: number, worry = 0): Pose => {
  const look: Look = { yaw, pitch, roll };
  return {
    eyes: [eyePlace(-1, look), eyePlace(1, look)],
    head: mechaHeadPose(yaw, pitch, roll),
    worry,
  };
};

export const CLASSIC: Look = { yaw: 0.44, pitch: -0.24, roll: -0.34 };
export const REST = pose(CLASSIC.yaw, CLASSIC.pitch, CLASSIC.roll);
export const SMILE = pose(0.18, -0.12, -0.2);
export const WINK = pose(0.24, -0.1, -0.18);
export const CURIOUS = [pose(-0.45, -0.1, 0.2), pose(0.56, -0.18, -0.32)] as const;
export const GLANCES = [
  pose(0.58, -0.02, -0.24),
  pose(0.14, 0.24, -0.1),
  pose(-0.24, -0.18, 0.16),
  pose(0.46, -0.26, -0.34),
] as const;

export const TSUN_HMPH = pose(-0.62, -0.2, 0.28, -0.72);
export const TSUN_PEEK = pose(0.42, -0.06, -0.14, -0.15);
export const QUIET_TILT = pose(-0.22, -0.04, 0.2);

const RESTS: Record<LogoPersonality, Pose> = {
  classic: REST,
  lively: pose(0.34, -0.26, -0.24),
  quiet: pose(0.18, -0.08, -0.1),
  tsundere: pose(-0.32, -0.18, 0.2),
};

const GLANCE_POOLS: Record<LogoPersonality, readonly Pose[]> = {
  classic: GLANCES,
  lively: [pose(0.66, -0.14, -0.3), pose(-0.52, -0.22, 0.28), pose(0.24, 0.24, -0.14), pose(-0.34, 0.1, 0.22)],
  quiet: [pose(0.32, -0.04, -0.12), pose(0.04, 0.14, -0.05), pose(-0.14, -0.06, 0.08)],
  tsundere: [pose(-0.56, -0.22, 0.26), pose(0.42, -0.06, -0.14), pose(-0.42, 0.08, 0.22)],
};

export const restFor = (personality: LogoPersonality): Pose => RESTS[personality];
export const glancesFor = (personality: LogoPersonality): readonly Pose[] => GLANCE_POOLS[personality];

const within = (v: number, most: number) => Math.min(most, Math.max(-most, v));
/** At work it watches the line being written: a few places along it, in order, and back to the start. */
export function watching({ line, bot }: Pick<LogoStyle, "line" | "bot">): Pose[] {
  return [0.2, 0.55, 0.95, 0].map((share) => {
    const [x, y] = line.points[Math.round(share * (line.points.length - 1))] ?? [50, 50];
    return pose(within((x - bot.x) / 60, 0.62), within((y - bot.y) / 75, 0.44), within((bot.x - x) / 260, 0.2));
  });
}
