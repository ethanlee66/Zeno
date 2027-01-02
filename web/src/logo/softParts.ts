import { BODY } from "./logoFur.ts";
import { SOFT_PLACE } from "./softBody.ts";

/** What Zeno and the bots of its crews have in common, as SVG text: the tile, a glowing line and the soft body that stands on it. */

const EDGE = "M50 0 C76 0,86 0,93 7 C100 14,100 24,100 50 C100 76,100 86,93 93 C86 100,76 100,50 100 C24 100,14 100,7 93 C0 86,0 76,0 50 C0 24,0 14,7 7 C14 0,24 0,50 0 Z";

/** Below this many pixels single hairs and blurred shadows are left out. */
const FINE_FROM = 52;
export const detailFor = (size: number): "fine" | "coarse" => (size >= FINE_FROM ? "fine" : "coarse");

export const stops = (list: ReadonlyArray<readonly [number, string, number?]>) =>
  list.map(([at, color, op]) => `<stop offset="${at}" stop-color="${color}"${op !== undefined ? ` stop-opacity="${op}"` : ""}/>`).join("");

export const softFilter = (id: string) => `<filter id="${id}-soft" x="-40%" y="-40%" width="180%" height="180%"><feGaussianBlur stdDeviation="2.4"/></filter>`;

/** `from`, `mid` and `to` run from the top left of the tile to its bottom right. */
export const tile = (id: string, [from, mid, to]: readonly [string, string, string], defs: string, inside: string, [edge, opacity]: readonly [string, number] = ["#fff", 0.22]) =>
  `<defs><clipPath id="${id}-tile"><path d="${EDGE}"/></clipPath>`
  + `<linearGradient id="${id}-bg" x1="20" y1="0" x2="80" y2="100" gradientUnits="userSpaceOnUse">${stops([[0, from], [0.52, mid], [1, to]])}</linearGradient>${defs}</defs>`
  + `<g clip-path="url(#${id}-tile)"><rect width="100" height="100" fill="url(#${id}-bg)"/>${inside}<path d="${EDGE}" fill="none" stroke="${edge}" stroke-opacity="${opacity}" stroke-width="1.6"/></g>`;

/** A line that shines on its tile. `d`: its outline, where it never moves. Needs `softFilter` when it is fine. */
export function glowingLine(id: string, fill: string, glow: string, detail: "fine" | "coarse", d = ""): string {
  const at = `data-line${d && ` d="${d}"`}`;
  return (detail === "fine" ? `<path ${at} fill="${glow}" fill-opacity=".67" filter="url(#${id}-soft)"/>` : `<path ${at} stroke="${glow}" stroke-opacity=".24" stroke-width="5"/>`)
    + `<path ${at} fill="${fill}"/>`;
}

/** The shade of a crossing line is shorter than the line, by this share of it at both ends. */
export const FRONT_SHADE = 0.27;
/** The part of a line that passes in front of the body, with its shade on the body. `d` and `shadeD`: their outlines, where they never move. */
export const crossingLine = (id: string, fill: string, shade: string, detail: "fine" | "coarse", d = "", shadeD = "") =>
  (detail === "fine" ? `<path data-front-shade${shadeD && ` d="${shadeD}"`} fill="${shade}" fill-opacity=".34" transform="translate(0 1.4)" filter="url(#${id}-soft)"/>` : "")
  + `<path data-front${d && ` d="${d}"`} fill="${fill}"/>`;

/** The radius of a soft body whose group has the scale 1. */
export const SOFT_RADIUS = BODY * 1.04;
/** Of a picture's units in those of the group. */
const UNIT = SOFT_RADIUS / 0.575;

export interface Standing {
  /** The colour and depth of the shade on the floor, and how far below the middle the body ends, in the units of its picture. */
  shadow: string; deep: number; low?: number;
  /** From the lit side of the body to its edge, at 0, 0.5, 0.8 and 1, and its outline: for a computer that cannot draw the picture. */
  skin: readonly [string, string, string, string]; plain?: string;
}
/** A soft body around 0 0 and the shade it throws. `picture`: see `softBody`. */
export function softBodyLayers(id: string, picture: string | null, { shadow, deep, low = 0.54, skin, plain = `<circle r="${BODY}"/>` }: Standing): { defs: string; layers: string } {
  const { x, y, size } = SOFT_PLACE, r = SOFT_RADIUS, px = (v: number) => (v * r).toFixed(2);
  return {
    defs: `<radialGradient id="${id}-floor">${stops([[0, shadow, deep], [0.55, shadow, deep * 0.45], [1, shadow, 0]])}</radialGradient>`
      + (picture ? "" : `<radialGradient id="${id}-skin" cx="0" cy="0" r="${BODY + 5}" fx="-11" fy="-13" gradientUnits="userSpaceOnUse">${stops([[0, skin[0]], [0.5, skin[1]], [0.8, skin[2]], [1, skin[3]]])}</radialGradient>`),
    layers: `<ellipse cx="${px(0.02)}" cy="${(low * 0.9 * UNIT).toFixed(2)}" rx="${px(1.12)}" ry="${px(0.336)}" fill="url(#${id}-floor)"/>`
      + (picture ? `<image href="${picture}" x="${px(x)}" y="${px(y)}" width="${px(size)}" height="${px(size)}"/>` : `<g fill="url(#${id}-skin)">${plain}</g>`),
  };
}
