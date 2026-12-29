import { BODY } from "./logoFur.ts";

/** Where the two eyes sit on a body of the radius `BODY` around 0 0. */

export interface Look { yaw: number; pitch: number; roll: number }
export interface EyePlace { x: number; y: number; tilt: number; wide: number }

const AZIMUTH = 0.35;
/** `side`: -1 the left eye, 1 the right one. */
export function eyePlace(side: -1 | 1, { yaw, pitch, roll }: Look): EyePlace {
  let x = Math.sin(side * AZIMUTH), y = 0, z = Math.cos(AZIMUTH);
  [y, z] = [z * Math.sin(pitch), z * Math.cos(pitch)];
  [x, z] = [x * Math.cos(yaw) + z * Math.sin(yaw), -x * Math.sin(yaw) + z * Math.cos(yaw)];
  [x, y] = [x * Math.cos(roll) - y * Math.sin(roll), x * Math.sin(roll) + y * Math.cos(roll)];
  return { x: x * 22.5, y: y * 22.5, tilt: (roll * 180) / Math.PI - x * y * 14, wide: Math.min(1, Math.max(0.46, Math.max(0.22, z) ** 0.72)) };
}

/** The smaller the body, the larger its eyes: they carry the look. */
export const eyeGrowth = (radius: number, detail: "fine" | "coarse"): number => 1 + (1 - Math.min(1, radius / BODY)) * (detail === "fine" ? 0.4 : 0.75);
