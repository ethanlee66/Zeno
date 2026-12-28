import { luminance } from "../utils/color";
import { BODY, furOf, lineFur } from "./logoFur";
import { fixed, outlineOf } from "./logoLine";
import type { LogoStyle } from "./logoStyle";
import type { LogoPose } from "./zenoLogoMotion";

/** Draws a logo as SVG text, and moves the parts of one that is on the page. */

export const LOGO_EDGE = "M50 0 C76 0,86 0,93 7 C100 14,100 24,100 50 C100 76,100 86,93 93 C86 100,76 100,50 100 C24 100,14 100,7 93 C0 86,0 76,0 50 C0 24,0 14,7 7 C14 0,24 0,50 0 Z";
const mix = (a: string, b: string, share: number) => `color-mix(in srgb, ${a}, ${b} ${share}%)`;

export interface TileColors { start: string; mid: string; end: string; glow: string; shadow: string }
/** The console's accent, as the page's own variables. A picture used outside the page needs real colours: `accentColors()`. */
export const ACCENT_TILE: TileColors = { start: "var(--logo-bg-start)", mid: "var(--logo-bg-mid)", end: "var(--logo-bg-end)", glow: "var(--logo-glow-start)", shadow: "var(--logo-shadow)" };

/** Pale tiles get a lighter gradient and shadow. */
const isPale = (tile: string) => tile !== "accent" && luminance(tile) > 0.43;

function tileColors({ tile: mid }: LogoStyle, accent: TileColors): TileColors {
  if (mid === "accent") return accent;
  const pale = isPale(mid);
  return { start: mix(mid, "#fff", pale ? 35 : 14), mid, end: mix(mid, "#000", pale ? 6 : 17), glow: luminance(mid) < 0.03 ? "#f8d286" : mix(mid, "#fff", 72), shadow: mix(mid, "#000", 62) };
}

/** Below this many pixels single hairs and blurred shadows are left out. */
const FINE_FROM = 52;
export const detailFor = (size: number): "fine" | "coarse" => (size >= FINE_FROM ? "fine" : "coarse");

const EYE = (color: string) => `<g data-eye><rect x="-4.4" y="-9.5" width="8.8" height="19" rx="4.4" fill="${color}"/>`
  + `<path d="M-5.4 1.8Q0-5.6 5.4 1.8" stroke="${color}" stroke-width="3.6" stroke-linecap="round" fill="none"/>`
  + `<path d="M-5 0Q0 3.6 5 0" stroke="${color}" stroke-width="3" stroke-linecap="round" fill="none"/></g>`;

/** What goes inside `<svg viewBox="0 0 100 100">`. `id` must be the logo's own on the page. */
export function logoMarkup(style: LogoStyle, id: string, detail: "fine" | "coarse", accent: TileColors = ACCENT_TILE): string {
  const t = tileColors(style, accent), pale = isPale(style.tile), fine = detail === "fine";
  // On a dark body the eyes are light.
  const { ink, skin } = style, dark = luminance(skin) < 0.18;
  const fur = style.furry ? furOf(detail) : null, radius = fur?.radius ?? BODY, reach = radius + (fur ? 6 : 2.5);
  const url = (part: string) => `url(#${id}-${part})`;
  const shade = mix(skin, t.shadow, dark ? 45 : 24), edge = mix(skin, t.mid, 20);
  const stops = (list: Array<[number, string]>) => list.map(([at, c]) => `<stop offset="${at}" stop-color="${c}"/>`).join("");
  const eyes = EYE(dark ? "#fff4d8" : "#17161a").repeat(2);
  return `<defs><clipPath id="${id}-tile"><path d="${LOGO_EDGE}"/></clipPath>`
    + `<linearGradient id="${id}-bg" x1="20" y1="0" x2="80" y2="100" gradientUnits="userSpaceOnUse">${stops([[0, t.start], [0.52, t.mid], [1, t.end]])}</linearGradient>`
    + `<radialGradient id="${id}-glow" cx="34" cy="66" r="46" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="${t.glow}"/><stop offset="1" stop-color="${t.glow}" stop-opacity="0"/></radialGradient>`
    + `<linearGradient id="${id}-ink" x1="20" y1="14" x2="80" y2="88" gradientUnits="userSpaceOnUse">${stops([[0, mix(ink, "#fff", 12)], [1, mix(ink, t.mid, luminance(ink) > 0.9 ? 12 : 6)]])}</linearGradient>`
    + `<radialGradient id="${id}-skin" data-shine cx="0" cy="0" r="${radius + 5}" fx="-11" fy="-13" gradientUnits="userSpaceOnUse">${stops([[0, mix(skin, "#fff", dark ? 20 : 70)], [0.5, skin], [0.8, mix(skin, t.shadow, 8)], [1, edge]])}</radialGradient>`
    + (fine
      ? `<filter id="${id}-soft" x="-40%" y="-40%" width="180%" height="180%"><feGaussianBlur stdDeviation="2.4"/></filter>`
      : `<radialGradient id="${id}-under" cx="0" cy="3.5" r="${reach + 2}" gradientUnits="userSpaceOnUse"><stop offset=".68" stop-color="${t.shadow}" stop-opacity="${pale ? 0.24 : 0.36}"/><stop offset="1" stop-color="${t.shadow}" stop-opacity="0"/></radialGradient>`)
    + `</defs><g clip-path="${url("tile")}"><rect width="100" height="100" fill="${url("bg")}"/><circle data-glow cx="34" cy="66" r="46" fill="${url("glow")}"/>`
    + `<g data-spin>${fine ? `<path data-line transform="translate(0 2)" fill="${t.shadow}" fill-opacity="${pale ? 0.18 : 0.3}" filter="${url("soft")}"/>` : ""}`
    + `<path data-line fill="${url("ink")}"/>${fur && fine ? `<path data-fur fill="${url("ink")}"/>` : ""}</g>`
    + `<g data-bot>${fine ? `<circle cy="3.4" r="${radius + 1.5}" fill="${t.shadow}" fill-opacity="${pale ? 0.26 : 0.38}" filter="${url("soft")}"/>` : `<circle cy="3.5" r="${reach + 2}" fill="${url("under")}"/>`}`
    + (fur?.under ? `<path d="${fur.under}" fill="${mix(skin, t.shadow, dark ? 40 : 18)}"/>` : "")
    + (fur ? `<path d="${fur.edge}" fill="${url("skin")}"/>` : "") + `<circle r="${radius}" fill="${url("skin")}"/>`
    + (fur?.shade ? `<path d="${fur.shade}" fill="${shade}" fill-opacity=".5"/><path d="${fur.light}" fill="${mix(skin, "#fff", dark ? 22 : 80)}" fill-opacity=".75"/>` : "")
    + eyes
    + `</g><path d="${LOGO_EDGE}" fill="none" stroke="#fff" stroke-opacity=".22" stroke-width="1.6"/></g>`;
}

/** The same bot in one colour, for the menu bar. The eyes are holes. */
export function logoStencil(style: LogoStyle, id: string): string {
  const fur = style.furry ? furOf("coarse") : null;
  return `<defs><mask id="${id}-eyes" maskUnits="userSpaceOnUse" x="-50" y="-50" width="100" height="100"><rect x="-50" y="-50" width="100" height="100" fill="#fff"/>${EYE("#000").repeat(2)}</mask></defs>`
    + `<path data-line stroke="#000" stroke-width="1.6"/><g data-bot><g mask="url(#${id}-eyes)">${fur ? `<path d="${fur.edge}"/>` : ""}<circle r="${fur?.radius ?? BODY}"/></g></g>`;
}

const EYE_AZIMUTH = 0.35;
function eyeAt(azimuth: number, { yaw, pitch, roll }: LogoPose) {
  let x = Math.sin(azimuth), y = 0, z = Math.cos(azimuth);
  [y, z] = [z * Math.sin(pitch), z * Math.cos(pitch)];
  [x, z] = [x * Math.cos(yaw) + z * Math.sin(yaw), -x * Math.sin(yaw) + z * Math.cos(yaw)];
  return { x: x * Math.cos(roll) - y * Math.sin(roll), y: x * Math.sin(roll) + y * Math.cos(roll), z };
}
const unit = (v: number) => Math.min(1, Math.max(0, v));

/** Everything about a pose that can be seen, as `[selector, index, attribute, value]`. */
function* attributes(pose: LogoPose, detail: "fine" | "coarse", furry: boolean): Generator<[string, number | null, string, string]> {
  const line = outlineOf(pose.lineX, pose.lineY, pose.lineW, detail === "fine" ? 1 : 2);
  yield ["[data-line]", null, "d", line];
  if (detail === "fine" && furry) yield ["[data-fur]", 0, "d", lineFur(pose.lineX, pose.lineY, pose.lineW)];
  yield ["[data-spin]", 0, "transform", `rotate(${fixed(pose.spin)} 50 50)`];
  yield ["[data-glow]", 0, "opacity", fixed(pose.glow)];
  const k = Math.max(4, pose.r) / BODY;
  yield ["[data-bot]", 0, "transform", `translate(${fixed(pose.x)} ${fixed(pose.y)}) scale(${fixed(k * pose.sx)} ${fixed(k * pose.sy)})`];
  yield ["[data-shine]", 0, "fx", fixed(-7 - pose.yaw * 9)];
  // The smaller the bot, the larger its eyes: they carry the look.
  const big = 1 + (1 - Math.min(1, k)) * (detail === "fine" ? 0.4 : 0.75);
  for (const i of [0, 1]) {
    const p = eyeAt(i ? EYE_AZIMUTH : -EYE_AZIMUTH, pose);
    const turn = (pose.roll * 180) / Math.PI - p.x * p.y * 14 + (i ? -17 : 17) * pose.worry;
    const wide = Math.min(1, Math.max(0.46, Math.max(0.22, p.z) ** 0.72)) * big, high = (big * (1 - pose.worry * 0.22)) / Math.max(0.6, pose.sy / pose.sx);
    yield ["[data-eye]", i, "transform", `translate(${fixed(p.x * 22.5)} ${fixed(p.y * 22.5)}) rotate(${fixed(turn)}) scale(${fixed(wide)} ${fixed(high)})`];
    yield ["[data-eye]>rect", i, "transform", `scale(1 ${fixed(Math.max(0.06, i ? pose.eyeR : pose.eyeL))})`];
    yield ["[data-eye]>rect", i, "opacity", fixed(unit(1 - Math.max(pose.happy, pose.closed) * 1.5))];
    yield ["[data-eye]>path:nth-of-type(1)", i, "opacity", fixed(unit(pose.happy * 1.4 - 0.3))];
    yield ["[data-eye]>path:nth-of-type(2)", i, "opacity", fixed(unit(pose.closed * 1.4 - 0.3))];
  }
}

/** Returns a function that shows a pose in the drawing inside `svg`. */
export function logoPainter(svg: Element, detail: "fine" | "coarse", furry: boolean): (pose: LogoPose) => void {
  const found = new Map<string, Element[]>(), shown = new Map<string, string>();
  return (pose) => {
    for (const [selector, index, name, value] of attributes(pose, detail, furry)) {
      const key = `${selector}${index}${name}`;
      if (shown.get(key) === value) continue;
      shown.set(key, value);
      let nodes = found.get(selector);
      if (!nodes) found.set(selector, nodes = [...svg.querySelectorAll(selector)]);
      (index === null ? nodes : nodes.slice(index, index + 1)).forEach((node) => node.setAttribute(name, value));
    }
  };
}
