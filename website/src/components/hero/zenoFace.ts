import { clamp01 } from "../../utils/ease";

export interface Palette {
  page: string;
  orb: string[];
  eye: string[];
  crescent: string[];
  shadow: string;
  /** "r, g, b" triplet for glow, rings and dust. */
  lightRgb: string;
}

export interface FacePose {
  yaw: number;
  pitch: number;
  roll: number;
  /** 1 = open, 0 = shut. */
  open: number;
  /** 0 = capsule eyes, 1 = smiling arcs. */
  happy: number;
}

/* Proportions taken from the Zeno logo, relative to the orb radius. */
const EYE_AZIMUTH = 0.34;
const EYE_WIDTH = 0.3;
const EYE_HEIGHT = 0.6;
const EYE_DEPTH = 0.82;

/** Pitch that puts the eyes `offset` radii above the orb centre. */
export function pitchForEyeOffset(offset: number): number {
  const s = offset / (EYE_DEPTH * Math.cos(EYE_AZIMUTH));
  return -Math.asin(Math.max(-0.95, Math.min(0.95, s)));
}

function drawEye(
  ctx: CanvasRenderingContext2D,
  side: -1 | 1,
  r: number,
  pose: FacePose,
  palette: Palette
) {
  const ax = Math.sin(side * EYE_AZIMUTH);
  const az = Math.cos(EYE_AZIMUTH);
  const y1 = az * Math.sin(pose.pitch);
  const z1 = az * Math.cos(pose.pitch);
  const x2 = ax * Math.cos(pose.yaw) + z1 * Math.sin(pose.yaw);
  const z2 = -ax * Math.sin(pose.yaw) + z1 * Math.cos(pose.yaw);
  const cr = Math.cos(pose.roll);
  const sr = Math.sin(pose.roll);
  const px = (x2 * cr - y1 * sr) * r * EYE_DEPTH;
  const py = (x2 * sr + y1 * cr) * r * EYE_DEPTH;

  ctx.save();
  ctx.translate(px, py);
  ctx.rotate(pose.roll - x2 * y1 * 0.24);
  ctx.scale(Math.max(0.46, Math.min(1, Math.pow(Math.max(0.22, z2), 0.72))), 1);

  const w = r * EYE_WIDTH;
  const h = r * EYE_HEIGHT * Math.max(0.72, Math.cos(pose.pitch));

  const capsuleAlpha = clamp01(1 - pose.happy * 1.4);
  if (capsuleAlpha > 0) {
    const eh = Math.max(w * 0.16, h * pose.open);
    const grad = ctx.createLinearGradient(-w / 2, -h / 2, w / 2, h / 2);
    palette.eye.forEach((c, i) => grad.addColorStop(i / (palette.eye.length - 1), c));
    ctx.globalAlpha = capsuleAlpha;
    ctx.fillStyle = grad;
    ctx.beginPath();
    ctx.roundRect(-w / 2, -eh / 2, w, eh, Math.min(w, eh) / 2);
    ctx.fill();
  }

  const smileAlpha = clamp01((pose.happy - 0.15) * 1.35);
  if (smileAlpha > 0) {
    ctx.globalAlpha = smileAlpha;
    ctx.strokeStyle = palette.eye[1];
    ctx.lineWidth = r * 0.12;
    ctx.lineCap = "round";
    ctx.beginPath();
    ctx.moveTo(-r * 0.19, r * 0.07);
    ctx.quadraticCurveTo(0, -r * 0.2, r * 0.19, r * 0.07);
    ctx.stroke();
  }
  ctx.restore();
}

export function drawOrb(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  r: number,
  pose: FacePose,
  palette: Palette
) {
  const glow = ctx.createRadialGradient(x, y, r * 0.96, x, y, r * 1.32);
  glow.addColorStop(0, `rgba(${palette.lightRgb}, 0.5)`);
  glow.addColorStop(0.3, `rgba(${palette.lightRgb}, 0.18)`);
  glow.addColorStop(1, `rgba(${palette.lightRgb}, 0)`);
  ctx.fillStyle = glow;
  ctx.beginPath();
  ctx.arc(x, y, r * 1.32, 0, Math.PI * 2);
  ctx.fill();

  const shade = ctx.createRadialGradient(
    x - (0.24 + pose.yaw * 0.2) * r,
    y - 0.5 * r,
    0,
    x,
    y,
    r
  );
  const stops = [0, 0.52, 0.8, 0.93, 1];
  palette.orb.forEach((c, i) => shade.addColorStop(stops[i] ?? 1, c));
  ctx.fillStyle = shade;
  ctx.beginPath();
  ctx.arc(x, y, r, 0, Math.PI * 2);
  ctx.fill();

  ctx.save();
  ctx.clip();
  ctx.translate(x, y);
  drawEye(ctx, -1, r, pose, palette);
  drawEye(ctx, 1, r, pose, palette);
  ctx.restore();
}

/** The logo's crescent: a disc bitten by a slightly larger, offset disc. */
export function drawCrescent(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  r: number,
  angle: number,
  palette: Palette
) {
  const outer = r * 1.38;
  const bite = r * 1.418;
  const outerShift = r * 0.18;
  const biteShift = -r * 0.051;
  const d = outerShift - biteShift;
  // Half-angle at which both circles meet, seen from each centre.
  const outerHalf = Math.acos((bite * bite - outer * outer - d * d) / (2 * d * outer));
  const biteHalf = Math.acos((bite * bite - outer * outer + d * d) / (2 * d * bite));

  ctx.save();
  ctx.translate(x, y);
  ctx.rotate(angle);
  const grad = ctx.createLinearGradient(0, -outer, 0, outer);
  grad.addColorStop(0, palette.crescent[0]);
  grad.addColorStop(0.5, palette.crescent[1]);
  grad.addColorStop(1, palette.crescent[2]);
  ctx.fillStyle = grad;
  ctx.shadowColor = `rgba(${palette.lightRgb}, 0.6)`;
  ctx.shadowBlur = r * 0.12;
  ctx.beginPath();
  ctx.arc(outerShift, 0, outer, -outerHalf, outerHalf);
  ctx.arc(biteShift, 0, bite, biteHalf, -biteHalf, true);
  ctx.closePath();
  ctx.fill();
  ctx.restore();
}
