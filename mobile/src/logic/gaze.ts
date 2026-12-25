/** Where Zeno's eyes sit on the ball for a direction it looks in; the numbers are those of the console's logo. */

export const ORB = { x: 52.5, y: 47.5, r: 27.5 };

interface EyePlace {
  x: number;
  y: number;
  tilt: number;
  wide: number;
  tall: number;
}
export interface Pose {
  eyes: readonly [EyePlace, EyePlace];
  /** Degrees the crescent gives way to the look. */
  lean: number;
}

const HALF_GAP = 0.34;
const FRONT = { yaw: 0.44, pitch: -0.24 };

function eye(alpha: number, yaw: number, pitch: number, roll: number): EyePlace {
  let x = Math.sin(alpha);
  let y = 0;
  let z = Math.cos(alpha);
  [y, z] = [y * Math.cos(pitch) + z * Math.sin(pitch), -y * Math.sin(pitch) + z * Math.cos(pitch)];
  [x, z] = [x * Math.cos(yaw) + z * Math.sin(yaw), -x * Math.sin(yaw) + z * Math.cos(yaw)];
  [x, y] = [x * Math.cos(roll) - y * Math.sin(roll), x * Math.sin(roll) + y * Math.cos(roll)];
  return {
    x: ORB.x + x * ORB.r * 0.82,
    y: ORB.y + y * ORB.r * 0.82,
    tilt: (roll * 180) / Math.PI - x * y * 14,
    wide: Math.min(1, Math.max(0.46, Math.max(0.22, z) ** 0.72)),
    tall: Math.min(1, 0.84 + Math.max(0, z) * 0.16),
  };
}

export function pose(yaw: number, pitch: number, roll: number): Pose {
  const lean = (yaw - FRONT.yaw) * -10 + (pitch - FRONT.pitch) * 8;
  return {
    eyes: [eye(-HALF_GAP, yaw, pitch, roll), eye(HALF_GAP, yaw, pitch, roll)],
    lean: Math.min(14, Math.max(-14, lean)),
  };
}

export const REST = pose(FRONT.yaw, FRONT.pitch, -0.34);
export const SMILE = pose(0.18, -0.12, -0.2);
export const WINK = pose(0.24, -0.1, -0.18);
export const CURIOUS = [pose(-0.45, -0.1, 0.2), pose(0.56, -0.18, -0.32)] as const;
/** At work it looks from side to side. */
export const BUSY = [pose(0.58, -0.04, -0.32), pose(-0.14, -0.16, -0.04)] as const;
export const GLANCES = [
  pose(0.58, -0.02, -0.24),
  pose(0.14, 0.24, -0.1),
  pose(-0.24, -0.18, 0.16),
  pose(0.46, -0.26, -0.34),
] as const;
