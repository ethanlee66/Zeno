/** Shared pure-SVG geometry for logo materials (`metal`, `slime`, `mecha`) and 3D mecha head projection. No DOM. */

export const SLIME_BODY =
  "M0 -25.6 C16.6 -25.6,28.5 -13.2,28.6 3.8 C28.6 18.6,18.2 27.2,0 27.2 C-18.2 27.2,-28.6 18.6,-28.6 3.8 C-28.5 -13.2,-16.6 -25.6,0 -25.6 Z";
export const SLIME_GLOSS_MAIN =
  "M-17.8 -11.4 C-14.4 -18.8,-5.2 -22.4,2.4 -20.6 C4.4 -20.0,3.8 -16.8,0.6 -16.8 C-4.6 -16.8,-10.8 -13.6,-13.8 -8.2 C-15.4 -5.4,-19.6 -7.6,-17.8 -11.4 Z";
export const SLIME_CAUSTIC =
  "M-17 16.5 C-9 23.2,9.5 24.4,19.2 15.8 C22.5 12.8,24.4 7.8,24.8 2.8 C25.6 14.5,16.5 25.4,0 25.4 C-10.2 25.4,-16.6 21.8,-17 16.5 Z";

export const METAL_CRESCENT =
  "M-19.2 -11.2 C-14.8 -20.4,-4.4 -24.8,6.2 -22.6 C1.2 -19.6,-5.8 -16.8,-11.0 -11.4 C-14.4 -7.8,-17.2 -3.2,-18.8 1.2 C-21.6 -3.0,-21.4 -7.4,-19.2 -11.2 Z";
export const METAL_HORIZON =
  "M-30 5.5 C-12 0.5,12 1.5,30 7.5 L30 16.5 C12 11.5,-12 11.0,-30 15.5 Z";
export const METAL_RIM_BOUNCE =
  "M-15.2 18.8 C-5.8 24.2,7.6 23.6,16.6 16.4 C21.0 12.6,23.2 8.0,24.6 2.8 C24.0 12.8,17.4 23.2,2.2 25.0 C-5.6 25.8,-11.8 23.2,-15.2 18.8 Z";

/** Four seamless outer nano-armor quadrants forming the full `r = 27.5` helmet sphere. */
export const MECHA_SHELLS = {
  top: "M-27.5 0 A27.5 27.5 0 0 1 27.5 0 L0 0 Z",
  left: "M-27.5 0 A27.5 27.5 0 0 0 0 27.5 L0 0 Z",
  right: "M27.5 0 A27.5 27.5 0 0 1 0 27.5 L0 0 Z",
  chin: "M-19.5 19.4 A27.5 27.5 0 0 0 19.5 19.4 L0 2 Z",
} as const;

/** Sculpted champagne-gold Iron Man faceplate (smooth curved temples + central forehead dip + aero chin). */
export const MECHA_FACE =
  "M-5.6 -15.8 C-2.0 -14.6,2.0 -14.6,5.6 -15.8 C10.8 -19.0,15.0 -16.8,17.8 -7.8 C18.8 -1.8,18.0 5.4,14.8 11.8 C12.0 17.0,7.2 19.6,0 19.6 C-7.2 19.6,-12.0 17.0,-14.8 11.8 C-18.0 5.4,-18.8 -1.8,-17.8 -7.8 C-15.0 -16.8,-10.8 -19.0,-5.6 -15.8 Z";
export const MECHA_FACE_GLOSS =
  "M-4.8 -14.2 C-1.6 -13.2,1.6 -13.2,4.8 -14.2 C9.2 -16.8,12.8 -15.0,14.8 -8.4 C9.8 -6.0,-9.8 -6.0,-14.8 -8.4 C-12.8 -15.0,-9.2 -16.8,-4.8 -14.2 Z";
export const MECHA_FACE_JAW =
  "M-13.6 9.2 C-7.2 13.0,7.2 13.0,13.6 9.2 C11.0 15.2,6.6 18.8,0 18.8 C-6.6 18.8,-11.0 15.2,-13.6 9.2 Z";

export interface MechaHeadPose {
  tx: number;
  ty: number;
  deg: number;
  sx: number;
  sy: number;
  eyeMicroX: number;
  eyeMicroY: number;
}

const clamp = (v: number, lo: number, hi: number) => (v < lo ? lo : v > hi ? hi : v);

/** Projects the Iron Man faceplate & locked eyes onto the 3D sphere so the entire helmet turns together. */
export function mechaHeadPose(yaw: number, pitch: number, roll: number): MechaHeadPose {
  const y0 = Math.sin(pitch), z0 = Math.cos(pitch);
  const x1 = z0 * Math.sin(yaw);
  const fx = x1 * Math.cos(roll) - y0 * Math.sin(roll);
  const fy = x1 * Math.sin(roll) + y0 * Math.cos(roll);
  return {
    tx: fx * 14.0,
    ty: fy * 13.0,
    deg: ((roll * 180) / Math.PI) * 0.78 - fx * fy * 12,
    sx: clamp(Math.cos(yaw * 0.85), 0.68, 1),
    sy: clamp(Math.cos(pitch * 0.85), 0.76, 1),
    eyeMicroX: clamp(yaw * 1.6, -1.5, 1.5),
    eyeMicroY: clamp(pitch * 1.4, -1.3, 1.3),
  };
}
