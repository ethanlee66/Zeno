import { eyeGrowth, type Look } from "./logoEyes.ts";
import { fixed, type LogoSign } from "./logoLine.ts";
import { logoShades } from "./logoShades.ts";
import type { LogoPersonality, LogoStyle } from "./logoStyle.ts";
import type { LogoPose } from "./zenoLogoMotion";

/** Faces the bot puts on for a moment. At rest it has its two plain eyes. The helmet of the mecha material has none. */
export type LogoFace = "shades" | "stars" | "blank" | "sly" | "sad" | "angry";

interface Colors { eye: string; skin: string; dark: boolean }
interface Face {
  look: Look;
  squash?: number;
  /** How far each eye is from the middle, and how high eyes and mouth sit: radians on the body. */
  eyeAzimuth: number; eyeHeight: number; mouthHeight: number;
  /** The right eye; the left one is its mirror image. */
  eye?: (colors: Colors, small: boolean) => string;
  mouth: string;
}

const glint = (x: number, y: number, r: number, color: string) => `<circle data-glint-dot="${x}" cx="${x}" cy="${y}" r="${r}" fill="${color}"/>`;
const bar = (d: string, color: string, width: number) => `<path d="${d}" stroke="${color}" stroke-width="${width}" stroke-linecap="round" fill="none"/>`;

/** `small`: a logo of a few dozen pixels, where thin parts would blur. */
export const FACES: Record<LogoFace, Face> = {
  shades: { look: { yaw: 0.16, pitch: -0.08, roll: -0.15 }, eyeAzimuth: 0.35, eyeHeight: -0.14, mouthHeight: 0.52, mouth: "M-5.5-.6Q1.5 5 7-2" },
  stars: {
    look: { yaw: 0.12, pitch: -0.12, roll: -0.12 }, eyeAzimuth: 0.42, eyeHeight: -0.12, mouthHeight: 0.5, mouth: "M-5.4-1.6Q0 5.6 5.4-1.6",
    eye: ({ eye, skin }, small) => `<ellipse rx="${small ? 8.2 : 7.2}" ry="${small ? 9.6 : 8.4}" fill="${eye}"/><path data-star d="M0-6.4Q1-1 5.4 0Q1 1 0 6.4Q-1 1-5.4 0Q-1-1 0-6.4Z" fill="${skin}"/>`,
  },
  blank: {
    look: { yaw: 0, pitch: 0, roll: 0 }, eyeAzimuth: 0.42, eyeHeight: -0.14, mouthHeight: 0.46, mouth: "M-6 0L6 0",
    eye: ({ eye, skin }, small) => (small ? `<circle r="6.4" fill="${eye}"/>` : `<circle r="7.6" fill="${eye}"/><circle r="6.1" fill="${skin}"/><circle r="4.7" fill="${eye}"/>`),
  },
  sly: {
    look: { yaw: 0.3, pitch: -0.06, roll: -0.16 }, eyeAzimuth: 0.42, eyeHeight: -0.1, mouthHeight: 0.46, mouth: "M-7 .6Q2 5.6 8.6-4",
    eye: ({ eye, skin }, small) => `<path d="M-7.6-.4L7.4-5.4C9 2.4 4.8 7.4 0 7.4C-4.4 7.4-7.6 4.2-7.6-.4Z" fill="${eye}" stroke="${eye}" stroke-width="1.6" stroke-linejoin="round"/>${small ? "" : glint(2.6, 1, 1.9, skin)}`,
  },
  sad: {
    look: { yaw: 0, pitch: 0.1, roll: 0.07 }, squash: 0.94, eyeAzimuth: 0.41, eyeHeight: -0.08, mouthHeight: 0.5, mouth: "M-4.6 2Q0-3 4.6 2",
    eye: ({ eye, skin }, small) => (small
      ? bar("M-5.6-4.6L6.4 2.6", eye, 6)
      : `<ellipse rx="6.6" ry="7.4" cy=".8" fill="${eye}"/>${glint(-1.8, -2, 2.3, skin)}${glint(2, 3.6, 1.2, skin)}${bar("M-6.4-12.4Q1-11.4 6.4-7.4", eye, 2.8)}`),
  },
  angry: {
    look: { yaw: 0, pitch: 0.04, roll: 0 }, squash: 0.95, eyeAzimuth: 0.4, eyeHeight: -0.08, mouthHeight: 0.52, mouth: "M-6 2.6Q0-4.4 6 2.6",
    eye: ({ eye }, small) => (small
      ? bar("M-6.6 2.8L7-5.6", eye, 6)
      : `<path d="M-6.4 1.6L6.6-4.6C7.6 2.6 4.6 7.6 .4 7.6C-3.6 7.6-6.4 5.4-6.4 1.6Z" fill="${eye}"/>${bar("M-7.6-2.4L7.8-9.6", eye, 3.2)}`),
  },
};

/** The face that goes with a sign. */
export function faceOfSign(sign: LogoSign, personality: LogoPersonality): LogoFace | null {
  if (sign === "done") return "shades";
  if (sign === "waiting") return "blank";
  if (sign === "failed") return personality === "tsundere" ? "angry" : "sad";
  return null;
}

const LENS = "M2.6-6.8H18.4Q21-6.8 20.6-4L19.6 2.4Q18.4 8 12.6 8H9.6Q4.6 8 3.4 3L2-4.4Q1.6-6.8 2.6-6.8Z";
const FRAME = "#0e0e12";
/** Sunglasses are dark on every body; on a dark one a light rim sets them off. */
function glasses(id: string, { eye, dark }: Colors, tile: string): string {
  const lens = `<path d="${LENS}" fill="url(#${id}-lens)"${dark ? ` stroke="${eye}" stroke-width="1.3"` : ""}/>`;
  return `<defs><linearGradient id="${id}-lens" x1="0" y1="-7" x2="0" y2="9" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="${FRAME}"/><stop offset=".6" stop-color="#1c1b22"/><stop offset="1" stop-color="${tile}"/></linearGradient>`
    + `<clipPath id="${id}-lenses"><path d="${LENS}"/><path d="${LENS}" transform="scale(-1 1)"/></clipPath></defs>`
    + `<g data-glasses>${bar("M-20.4-5L-25.6-3.4M20.4-5L25.6-3.4M-3-4.8Q0-6.6 3-4.8", dark ? eye : FRAME, 2.6)}${lens}<g transform="scale(-1 1)">${lens}</g>`
    + `<g clip-path="url(#${id}-lenses)"><path d="M8-9L4 9M-13-9L-17 9" stroke="#fff" stroke-opacity=".3" stroke-width="3.4"/><path data-sweep d="M-32-12L-38 12" stroke="#fff" stroke-opacity=".85" stroke-width="5"/></g></g>`;
}

export function faceMarkup(key: LogoFace, style: LogoStyle, id: string, small: boolean): string {
  const { eye, dark } = logoShades(style), face = FACES[key], colors = { eye, dark, skin: style.skin };
  const right = face.eye?.(colors, small);
  // Light falls on both eyes from the same side, so the glints are not mirrored with the left one.
  const left = right?.replace(/data-glint-dot="(-?[\d.]+)" cx="[^"]+"/g, (_, x: string) => `cx="${-Number(x)}"`);
  return (right ? `<g data-face-eye><g transform="scale(-1 1)">${left}</g></g><g data-face-eye>${right}</g>` : "")
    + `<g data-mouth>${bar(face.mouth, eye, small ? 3.6 : 2.6)}</g>${key === "shades" ? glasses(id, colors, style.tile) : ""}`;
}

/** Where a place on the body is seen when the bot turns its head, like `eyePlace` for the plain eyes. */
function placeOn(azimuth: number, height: number, { yaw, pitch, roll }: Look) {
  let x = Math.sin(azimuth) * Math.cos(height), y = Math.sin(height), z = Math.cos(azimuth) * Math.cos(height);
  [y, z] = [y * Math.cos(pitch) + z * Math.sin(pitch), z * Math.cos(pitch) - y * Math.sin(pitch)];
  [x, z] = [x * Math.cos(yaw) + z * Math.sin(yaw), z * Math.cos(yaw) - x * Math.sin(yaw)];
  [x, y] = [x * Math.cos(roll) - y * Math.sin(roll), x * Math.sin(roll) + y * Math.cos(roll)];
  return { x: x * 23, y: y * 23, turn: (roll * 180) / Math.PI, wide: Math.max(0.5, z) ** 0.6 };
}

const unit = (v: number) => Math.min(1, Math.max(0, v));

/** Shows the face of a pose. Its parts are put into the drawing when they are first needed, so a logo at rest stays small. */
export function facePainter(svg: Element, detail: "fine" | "coarse", style: LogoStyle): (pose: LogoPose) => void {
  const host = svg.querySelector("[data-face]"), small = detail === "coarse";
  let worn: LogoFace | null = null;
  const show = (node: Element, on: boolean) => { if (on) node.removeAttribute("display"); else node.setAttribute("display", "none"); };
  const plainEyes = (on: boolean) => svg.querySelectorAll("[data-eye]").forEach((eye) => show(eye, on));
  // What an earlier painter of the same drawing left behind.
  if (host?.firstChild) { host.innerHTML = ""; plainEyes(true); }

  return (pose) => {
    if (!host || (!pose.face && !worn)) return;
    if (pose.face !== worn) {
      worn = pose.face;
      host.innerHTML = worn ? faceMarkup(worn, style, host.getAttribute("data-face")!, small) : "";
      if (!worn) { plainEyes(true); return; }
    }
    const face = FACES[worn!], open = Math.max(0, pose.faceOpen), seen = open > 0.05, away = 1 - pose.faceDrop;
    const grow = 1 + (eyeGrowth(Math.max(4, pose.r), detail) - 1) * 0.55;
    const covered = worn === "shades" ? pose.eyeL < 0.3 && away < 0.5 : seen && pose.eyeL < 0.5;
    plainEyes(!covered);

    host.querySelectorAll("[data-face-eye]").forEach((eye, i) => {
      const p = placeOn((i ? 1 : -1) * face.eyeAzimuth * (small ? 1.06 : 1), face.eyeHeight, pose);
      show(eye, seen);
      eye.setAttribute("transform", `translate(${fixed(p.x)} ${fixed(p.y)}) rotate(${fixed(p.turn)}) scale(${fixed(p.wide * grow)} ${fixed(grow * open)})`);
    });
    host.querySelectorAll("[data-star]").forEach((star, i) => {
      const turned = unit((pose.faceAge - 0.16) / 0.5);
      star.setAttribute("transform", `rotate(${fixed((1 - turned) * (i ? 90 : -90))}) scale(${fixed((small ? 1.25 : 1) * (1 + 0.18 * Math.sin(Math.PI * turned)) * Math.min(1, turned * 3))})`);
    });
    const m = placeOn(0, face.mouthHeight, pose), mouth = host.querySelector("[data-mouth]")!;
    show(mouth, seen);
    mouth.setAttribute("transform", `translate(${fixed(m.x)} ${fixed(m.y)}) rotate(${fixed(m.turn)}) scale(${fixed(m.wide * grow * open)} ${fixed(grow * Math.min(1, open))})`);
    if (worn !== "shades") return;
    const g = placeOn(0, face.eyeHeight, pose);
    host.querySelector("[data-glasses]")!.setAttribute("transform", `translate(${fixed(g.x)} ${fixed(g.y - away * 78)}) rotate(${fixed(g.turn - away * 26)}) scale(${fixed(g.wide * grow)} ${fixed(grow)})`);
    host.querySelector("[data-sweep]")!.setAttribute("transform", `translate(${fixed(unit((pose.faceAge - 0.55) / 0.5) * 84)} 0)`);
  };
}
