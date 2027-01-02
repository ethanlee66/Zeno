import { eyeGrowth, eyePlace } from "./logoEyes.ts";
import { facePainter } from "./logoFaces.ts";
import { BODY, furOf, lineFur } from "./logoFur.ts";
import { fixed, outlineOf } from "./logoLine.ts";
import {
  MECHA_FACE, MECHA_FACE_GLOSS, MECHA_FACE_JAW, MECHA_SHELLS,
  METAL_CRESCENT, METAL_HORIZON, METAL_RIM_BOUNCE,
  SLIME_BODY, SLIME_CAUSTIC, SLIME_GLOSS_MAIN, mechaHeadPose,
} from "./logoMaterials.ts";
import { logoShades } from "./logoShades.ts";
import type { LogoMaterial, LogoStyle } from "./logoStyle.ts";
import { mix } from "./themeColors.ts";
import type { LogoPose } from "./zenoLogoMotion";

/** Draws a logo as SVG text, and moves the parts of one that is on the page. */

export const LOGO_EDGE = "M50 0 C76 0,86 0,93 7 C100 14,100 24,100 50 C100 76,100 86,93 93 C86 100,76 100,50 100 C24 100,14 100,7 93 C0 86,0 76,0 50 C0 24,0 14,7 7 C14 0,24 0,50 0 Z";
const WHITE = "#ffffff", BLACK = "#000000";

/** Below this many pixels single hairs and blurred shadows are left out. */
const FINE_FROM = 52;
export const detailFor = (size: number): "fine" | "coarse" => (size >= FINE_FROM ? "fine" : "coarse");

const EYE = (color: string, attr = "data-eye") => `<g ${attr}><rect x="-4.4" y="-9.5" width="8.8" height="19" rx="4.4" fill="${color}"/>`
  + `<path d="M-5.4 1.8Q0-5.6 5.4 1.8" stroke="${color}" stroke-width="3.6" stroke-linecap="round" fill="none"/>`
  + `<path d="M-5 0Q0 3.6 5 0" stroke="${color}" stroke-width="3" stroke-linecap="round" fill="none"/></g>`;

const MECHA_EYE = (arc: string, core: string) => `<g data-eye>`
  + `<g data-mrect>`
  + `<rect x="-5.2" y="-7.6" width="10.4" height="16.2" rx="4.6" fill="#0f1b2e" fill-opacity=".3"/>`
  + `<rect data-ebloom x="-6" y="-8.8" width="12" height="17.6" rx="5.4" fill="${arc}" fill-opacity=".4"/>`
  + `<rect data-eglow x="-4.4" y="-7.2" width="8.8" height="14.4" rx="4" fill="${arc}" fill-opacity=".82"/>`
  + `<rect data-ecore x="-3" y="-5.6" width="6" height="11.2" rx="2.7" fill="${core}"/>`
  + `</g>`
  + `<path d="M-5.2 1.6Q0-5.2 5.2 1.6" stroke="#0f1b2e" stroke-width="4.8" stroke-linecap="round" fill="none" opacity=".22"/>`
  + `<path d="M-5.2 1.6Q0-5.2 5.2 1.6" stroke="${arc}" stroke-width="4.2" stroke-linecap="round" fill="none" opacity=".55"/>`
  + `<path d="M-5.2 1.6Q0-5.2 5.2 1.6" stroke="${core}" stroke-width="2.2" stroke-linecap="round" fill="none"/>`
  + `<path d="M-4.8 0Q0 3 4.8 0" stroke="${core}" stroke-width="2.4" stroke-linecap="round" fill="none" opacity=".85"/></g>`;

const stops = (list: ReadonlyArray<readonly [number, string, number?]>) =>
  list.map(([at, color, op]) => `<stop offset="${at}" stop-color="${color}"${op !== undefined ? ` stop-opacity="${op}"` : ""}/>`).join("");

/** What goes inside `<svg viewBox="0 0 100 100">`. `id` must be the logo's own on the page. */
export function logoMarkup(style: LogoStyle, id: string, detail: "fine" | "coarse"): string {
  const { tile: t, pale, dark, ...c } = logoShades(style), fine = detail === "fine";
  const mat = style.material;
  const fur = mat === "fur" ? furOf(detail) : null, radius = fur?.radius ?? BODY, reach = radius + (fur ? 6 : 2.5);
  const url = (part: string) => `url(#${id}-${part})`;
  const eyes = mat === "mecha" ? MECHA_EYE(c.mecha.arc, c.mecha.arcCore).repeat(2) : EYE(c.eye).repeat(2);

  let extraDefs = "";
  let lineLayers = "";
  let bodyLayers = "";

  if (mat === "metal") {
    extraDefs += `<linearGradient id="${id}-ink" x1="12" y1="8" x2="88" y2="92" gradientUnits="userSpaceOnUse">${stops([[0, c.metal.inkHi], [0.28, c.metal.inkMid], [0.56, c.metal.inkBand], [0.82, c.metal.inkBounce], [1, c.metal.inkMid]])}</linearGradient>`;
    lineLayers = (fine ? `<path data-line transform="translate(0 2.2)" fill="${t.shadow}" fill-opacity="${pale ? 0.22 : 0.36}" filter="${url("soft")}"/>` : "")
      + `<path data-line fill="${url("ink")}"/>`
      + (fine ? `<path data-line-hi transform="translate(-.75 -.85)" fill="${WHITE}" fill-opacity=".46"/>` : "");
  } else if (mat === "slime") {
    extraDefs += `<linearGradient id="${id}-ink" x1="16" y1="10" x2="84" y2="90" gradientUnits="userSpaceOnUse">${stops([[0, mix(style.ink, WHITE, 0.35), 0.78], [0.55, style.ink, 0.84], [1, c.slime.inkRim, 0.94]])}</linearGradient>`;
    lineLayers = (fine ? `<path data-line transform="translate(0 2.2)" fill="${t.shadow}" fill-opacity="${pale ? 0.16 : 0.26}" filter="${url("soft")}"/>` : "")
      + `<path data-line fill="${url("ink")}" stroke="${c.slime.inkRim}" stroke-opacity=".28" stroke-width=".9"/>`
      + (fine ? `<path data-line-hi transform="translate(-.9 -1.05)" fill="${WHITE}" fill-opacity=".52"/>` : "");
  } else if (mat === "mecha") {
    extraDefs += `<linearGradient id="${id}-ink" x1="14" y1="10" x2="86" y2="90" gradientUnits="userSpaceOnUse">${stops([[0, mix(style.ink, WHITE, 0.45)], [0.5, style.ink], [1, mix(style.ink, c.mecha.arc, 0.35)]])}</linearGradient>`;
    lineLayers = (fine ? `<path data-line fill="${style.ink}" fill-opacity=".34" filter="${url("soft")}"/>` : "")
      + `<path data-line fill="${url("ink")}" fill-opacity=".92"/>`
      + (fine ? `<path data-line-core fill="${WHITE}" fill-opacity=".82"/>` : "");
  } else {
    extraDefs += `<linearGradient id="${id}-ink" x1="20" y1="14" x2="80" y2="88" gradientUnits="userSpaceOnUse">${stops([[0, c.ink[0]], [1, c.ink[1]]])}</linearGradient>`;
    lineLayers = (fine ? `<path data-line transform="translate(0 2)" fill="${t.shadow}" fill-opacity="${pale ? 0.18 : 0.3}" filter="${url("soft")}"/>` : "")
      + `<path data-line fill="${url("ink")}"/>${fur && fine ? `<path data-fur fill="${url("ink")}"/>` : ""}`;
  }

  if (mat === "mecha") {
    const m = c.mecha;
    extraDefs += `<clipPath id="${id}-mclip"><circle r="${radius}"/></clipPath>`
      + `<clipPath id="${id}-fclip"><path d="${MECHA_FACE}"/></clipPath>`
      + `<radialGradient id="${id}-innerskin" cx="0" cy="0" r="${radius + 3}" fx="-10" fy="-12" gradientUnits="userSpaceOnUse">${stops([[0, m.innerSkin[0]], [0.5, m.innerSkin[1]], [0.8, m.innerSkin[2]], [1, m.innerSkin[3]]])}</radialGradient>`
      + `<radialGradient id="${id}-shell" data-metal-grad cx="-6" cy="-10" r="38" fx="-11" fy="-14" gradientUnits="userSpaceOnUse">${stops([[0, m.shellHi], [0.34, m.shellMid], [0.78, m.shellDeep], [0.95, m.shellMid], [1, m.shellRim]])}</radialGradient>`
      + `<linearGradient id="${id}-face" data-face-grad x1="-14" y1="-20" x2="16" y2="22" gradientUnits="userSpaceOnUse">${stops([[0, m.faceHi], [0.3, m.faceMid], [0.64, m.faceWarm], [0.88, m.faceBounce], [1, m.faceMid]])}</linearGradient>`
      + `<radialGradient id="${id}-dome" data-shine cx="0" cy="0" r="${radius + 2}" fx="-11" fy="-14" gradientUnits="userSpaceOnUse">${stops([[0, WHITE, 0.34], [0.35, WHITE, 0.06], [0.74, BLACK, 0], [1, BLACK, 0.24]])}</radialGradient>`
      + `<linearGradient id="${id}-mcresc" x1="-19" y1="-23" x2="4" y2="-4" gradientUnits="userSpaceOnUse">${stops([[0, WHITE, 0.62], [0.58, WHITE, 0.16], [1, WHITE, 0]])}</linearGradient>`
      + `<linearGradient id="${id}-glint" x1="-18" y1="-28" x2="18" y2="28" gradientUnits="userSpaceOnUse">${stops([[0, WHITE, 0], [0.42, WHITE, 0], [0.5, WHITE, 0.72], [0.58, WHITE, 0], [1, WHITE, 0]])}</linearGradient>`
      + `<radialGradient id="${id}-flash" cx="0" cy="0" r="35" gradientUnits="userSpaceOnUse">${stops([[0, m.arcCore, 0.85], [0.45, m.arc, 0.42], [1, m.arc, 0]])}</radialGradient>`;
    const shadow = fine
      ? `<circle cy="4" r="${radius + 1.5}" fill="${t.shadow}" fill-opacity="${pale ? 0.28 : 0.5}" filter="${url("soft")}"/>`
      : `<circle cy="3.5" r="${reach + 2}" fill="${url("under")}"/>`;
    const innerEyes = EYE(m.innerEye, "data-inner-eye").repeat(2);
    const cavityEyes = EYE(m.innerEye, "data-cavity-eye").repeat(2);
    bodyLayers = shadow
      + `<circle data-mflash r="35" fill="${url("flash")}" opacity="0"/>`
      + `<g clip-path="${url("mclip")}">`
      + `<g data-inner-zeno><circle r="${radius}" fill="${url("innerskin")}"/>${innerEyes}</g>`
      + `<g data-armor="top"><path d="${MECHA_SHELLS.top}" fill="${url("shell")}" stroke="${url("shell")}" stroke-width=".9" stroke-linejoin="round"/></g>`
      + `<g data-armor="left"><path d="${MECHA_SHELLS.left}" fill="${url("shell")}" stroke="${url("shell")}" stroke-width=".9" stroke-linejoin="round"/></g>`
      + `<g data-armor="right"><path d="${MECHA_SHELLS.right}" fill="${url("shell")}" stroke="${url("shell")}" stroke-width=".9" stroke-linejoin="round"/></g>`
      + `<g data-armor="chin"><path d="${MECHA_SHELLS.chin}" fill="${url("shell")}" stroke="${url("shell")}" stroke-width=".9" stroke-linejoin="round"/></g>`
      + `<g data-mecha-head>`
      + `<g data-visor-cavity opacity="0"><path d="${MECHA_FACE}" fill="${m.shellDeep}" fill-opacity=".72" transform="scale(1.03)"/><g clip-path="${url("fclip")}"><circle r="${radius}" fill="${url("innerskin")}"/>${cavityEyes}</g></g>`
      + `<g data-armor="face"><path d="${MECHA_FACE}" transform="translate(0 1.4)" fill="#240505" fill-opacity=".34"/><path d="${MECHA_FACE}" fill="${url("face")}"/><path d="${MECHA_FACE_GLOSS}" fill="${WHITE}" fill-opacity=".22"/><path d="${MECHA_FACE_JAW}" fill="${m.faceWarm}" fill-opacity=".26"/><path d="${MECHA_FACE}" fill="none" stroke="${WHITE}" stroke-opacity=".48" stroke-width="${fine ? 0.72 : 0.9}"/>`
      + (fine ? `<path d="M-9 11.8Q0 14.2 9 11.8" fill="none" stroke="${m.faceWarm}" stroke-opacity=".42" stroke-width=".8" stroke-linecap="round"/>` : "")
      + eyes + `</g></g>`
      + `<g data-armor-sheen><circle r="${radius}" fill="${url("dome")}"/><path data-spec d="${METAL_CRESCENT}" fill="${url("mcresc")}"/>`
      + (fine ? `<ellipse cx="-11.5" cy="-16.2" rx="3.8" ry="1.8" transform="rotate(-26 -11.5 -16.2)" fill="${WHITE}" fill-opacity=".62"/><rect data-glint x="-52" y="-36" width="24" height="72" transform="rotate(24) translate(-56 0)" fill="${url("glint")}"/>` : "")
      + `</g></g><circle r="${radius - 0.55}" fill="none" stroke="${WHITE}" stroke-opacity=".26" stroke-width="${fine ? 1.05 : 1.3}"/>`;
  } else if (mat === "metal") {
    const m = c.metal;
    extraDefs += `<clipPath id="${id}-mclip"><circle r="${radius}"/></clipPath>`
      + `<linearGradient id="${id}-skin" data-metal-grad x1="-14" y1="-28" x2="16" y2="28" gradientUnits="userSpaceOnUse">${stops([[0, m.hi], [0.26, m.upper], [0.52, m.midBand], [0.69, m.band], [0.84, m.bounce], [1, m.edge]])}</linearGradient>`
      + `<linearGradient id="${id}-mhoriz" x1="0" y1="0" x2="0" y2="18" gradientUnits="userSpaceOnUse">${stops([[0, m.band, 0], [0.28, m.band, 0.62], [0.68, m.band, 0.48], [1, m.bounce, 0]])}</linearGradient>`
      + `<radialGradient id="${id}-msphere" data-shine cx="0" cy="0" r="${radius + 3}" fx="-10" fy="-13" gradientUnits="userSpaceOnUse">${stops([[0, WHITE, dark ? 0.42 : 0.62], [0.32, WHITE, 0.12], [0.68, BLACK, 0], [0.9, BLACK, 0.2], [1, BLACK, 0.36]])}</radialGradient>`
      + `<linearGradient id="${id}-bevel" x1="-24" y1="-24" x2="24" y2="24" gradientUnits="userSpaceOnUse">${stops([[0, m.bevelHi, 0.94], [0.46, m.bevelHi, 0.18], [0.74, m.bevelLo, 0.52], [1, m.bounce, 0.78]])}</linearGradient>`
      + `<linearGradient id="${id}-glint" x1="-18" y1="-28" x2="18" y2="28" gradientUnits="userSpaceOnUse">${stops([[0, WHITE, 0], [0.42, WHITE, 0], [0.5, WHITE, 0.68], [0.58, WHITE, 0], [1, WHITE, 0]])}</linearGradient>`
      + `<linearGradient id="${id}-mcresc" x1="-19" y1="-23" x2="4" y2="-4" gradientUnits="userSpaceOnUse">${stops([[0, WHITE, dark ? 0.74 : 0.92], [0.62, WHITE, 0.24], [1, WHITE, 0]])}</linearGradient>`
      + `<radialGradient id="${id}-mbounce" cx="5" cy="22" r="22" gradientUnits="userSpaceOnUse">${stops([[0, m.bounce, dark ? 0.72 : 0.66], [0.65, m.bounce, 0.22], [1, m.bounce, 0]])}</radialGradient>`;
    const shadow = fine
      ? `<circle cy="3.8" r="${radius + 1.2}" fill="${t.shadow}" fill-opacity="${pale ? 0.3 : 0.44}" filter="${url("soft")}"/>`
      : `<circle cy="3.5" r="${reach + 2}" fill="${url("under")}"/>`;
    const brushed = fine
      ? `<g opacity=".12" stroke="${WHITE}" fill="none" stroke-linecap="round"><path d="M-24-7Q0-15 24-7" stroke-width=".65"/><path d="M-25 3Q0-4 25 3" stroke-width=".55" stroke="${BLACK}"/><path d="M-22 14Q0 9 22 14" stroke-width=".65"/></g>`
      : "";
    bodyLayers = shadow
      + `<g clip-path="${url("mclip")}"><circle r="${radius}" fill="${url("skin")}"/><path data-mhoriz d="${METAL_HORIZON}" fill="${url("mhoriz")}"/><circle r="${radius}" fill="${url("msphere")}"/>${brushed}`
      + `<g data-spec><path d="${METAL_CRESCENT}" fill="${url("mcresc")}"/><ellipse cx="-11.2" cy="-15.2" rx="3.8" ry="2.2" transform="rotate(-30 -11.2 -15.2)" fill="${WHITE}" fill-opacity="${dark ? 0.78 : 0.92}"/></g>`
      + `<path d="${METAL_RIM_BOUNCE}" fill="${url("mbounce")}"/>`
      + (fine ? `<rect data-glint x="-52" y="-36" width="26" height="72" transform="rotate(24) translate(-56 0)" fill="${url("glint")}"/>` : "")
      + `</g><circle r="${radius - 0.55}" fill="none" stroke="${url("bevel")}" stroke-width="${fine ? 1.35 : 1.7}"/>${eyes}`;
  } else if (mat === "slime") {
    const s = c.slime, baseOp = dark ? 0.72 : 0.56, midOp = dark ? 0.84 : 0.72;
    extraDefs += `<clipPath id="${id}-sclip"><path d="${SLIME_BODY}"/></clipPath>`
      + `<radialGradient id="${id}-skin" data-shine cx="-3" cy="-5" r="34" fx="-10" fy="-12" gradientUnits="userSpaceOnUse">${stops([[0, s.core, baseOp], [0.48, s.mid, midOp], [0.8, s.rim, 0.9], [1, s.edge, 0.96]])}</radialGradient>`
      + `<radialGradient id="${id}-caustic" cx="6" cy="20" r="24" fx="7" fy="21" gradientUnits="userSpaceOnUse">${stops([[0, s.caustic, dark ? 0.56 : 0.78], [0.58, s.causticTile, 0.28], [1, s.causticTile, 0]])}</radialGradient>`
      + `<radialGradient id="${id}-scaustic" cx="3" cy="8" r="19" gradientUnits="userSpaceOnUse">${stops([[0, s.caustic, 0.45], [0.7, s.causticTile, 0.14], [1, s.causticTile, 0]])}</radialGradient>`;
    const shadow = fine
      ? `<ellipse cx="0" cy="5.5" rx="28.5" ry="25" fill="${t.shadow}" fill-opacity="${pale ? 0.2 : 0.3}" filter="${url("soft")}"/><ellipse cx="2.5" cy="9.5" rx="18" ry="13.5" fill="${url("scaustic")}" filter="${url("soft")}"/>`
      : `<circle cy="3.5" r="${reach + 2}" fill="${url("under")}"/>`;
    const bubbles = fine
      ? `<g data-bubbles><circle cx="-17.5" cy="12.5" r="2.5" fill="${WHITE}" fill-opacity=".26" stroke="${WHITE}" stroke-opacity=".48" stroke-width=".65"/><circle cx="-18.2" cy="11.8" r=".7" fill="${WHITE}" fill-opacity=".75"/><circle cx="-13.2" cy="18.2" r="1.35" fill="${WHITE}" fill-opacity=".32" stroke="${WHITE}" stroke-opacity=".45" stroke-width=".5"/><circle cx="18.4" cy="11.5" r="2" fill="${WHITE}" fill-opacity=".24" stroke="${WHITE}" stroke-opacity=".45" stroke-width=".6"/><circle cx="17.8" cy="10.9" r=".55" fill="${WHITE}" fill-opacity=".72"/><circle cx="15.2" cy="-13.2" r="1.3" fill="${WHITE}" fill-opacity=".34"/></g>`
      : "";
    bodyLayers = shadow
      + `<g clip-path="${url("sclip")}"><path d="${SLIME_BODY}" fill="${url("skin")}"/><path d="${SLIME_CAUSTIC}" fill="${url("caustic")}"/>${bubbles}`
      + `<g data-spec><path d="${SLIME_GLOSS_MAIN}" fill="${WHITE}" fill-opacity="${dark ? 0.72 : 0.86}"/><ellipse cx="-17.8" cy="-3.6" rx="2.1" ry="2.7" transform="rotate(-18 -17.8 -3.6)" fill="${WHITE}" fill-opacity="${dark ? 0.56 : 0.72}"/>`
      + (fine ? `<path d="M10.5 21.8C15.8 20.4 20.4 16.4 22.8 11.4" fill="none" stroke="${WHITE}" stroke-opacity=".52" stroke-width="1.35" stroke-linecap="round"/>` : "")
      + `</g></g><path d="${SLIME_BODY}" fill="none" stroke="${s.stroke}" stroke-opacity="${dark ? 0.34 : 0.55}" stroke-width="${fine ? 1.15 : 1.5}"/>${eyes}`;
  } else {
    extraDefs += `<radialGradient id="${id}-skin" data-shine cx="0" cy="0" r="${radius + 5}" fx="-11" fy="-13" gradientUnits="userSpaceOnUse">${stops([[0, c.skin[0]], [0.5, c.skin[1]], [0.8, c.skin[2]], [1, c.skin[3]]])}</radialGradient>`;
    bodyLayers = (fine ? `<circle cy="3.4" r="${radius + 1.5}" fill="${t.shadow}" fill-opacity="${pale ? 0.26 : 0.38}" filter="${url("soft")}"/>` : `<circle cy="3.5" r="${reach + 2}" fill="${url("under")}"/>`)
      + (fur?.under ? `<path d="${fur.under}" fill="${c.under}"/>` : "")
      + (fur ? `<path d="${fur.edge}" fill="${url("skin")}"/>` : "") + `<circle r="${radius}" fill="${url("skin")}"/>`
      + (fur?.shade ? `<path d="${fur.shade}" fill="${c.shade}" fill-opacity=".5"/><path d="${fur.light}" fill="${c.light}" fill-opacity=".75"/>` : "")
      + eyes;
  }

  return `<defs><clipPath id="${id}-tile"><path d="${LOGO_EDGE}"/></clipPath>`
    + `<linearGradient id="${id}-bg" x1="20" y1="0" x2="80" y2="100" gradientUnits="userSpaceOnUse">${stops([[0, t.start], [0.52, t.mid], [1, t.end]])}</linearGradient>`
    + `<radialGradient id="${id}-glow" cx="34" cy="66" r="46" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="${t.glow}"/><stop offset="1" stop-color="${t.glow}" stop-opacity="0"/></radialGradient>`
    + extraDefs
    + (fine
      ? `<filter id="${id}-soft" x="-40%" y="-40%" width="180%" height="180%"><feGaussianBlur stdDeviation="2.4"/></filter>`
      : `<radialGradient id="${id}-under" cx="0" cy="3.5" r="${reach + 2}" gradientUnits="userSpaceOnUse"><stop offset=".68" stop-color="${t.shadow}" stop-opacity="${pale ? 0.24 : 0.36}"/><stop offset="1" stop-color="${t.shadow}" stop-opacity="0"/></radialGradient>`)
    + `</defs><g clip-path="${url("tile")}"><rect width="100" height="100" fill="${url("bg")}"/><circle data-glow cx="34" cy="66" r="46" fill="${url("glow")}"/>`
    + `<g data-spin>${lineLayers}</g><g data-bot>${bodyLayers}${mat === "mecha" ? "" : `<g data-face="${id}"/>`}</g><path d="${LOGO_EDGE}" fill="none" stroke="#fff" stroke-opacity=".22" stroke-width="1.6"/></g>`;
}

/** The same bot in one colour, for the menu bar. The eyes are holes. */
export function logoStencil(style: LogoStyle, id: string): string {
  const fur = style.material === "fur" ? furOf("coarse") : null;
  const shape = style.material === "slime"
    ? `<path d="${SLIME_BODY}"/>`
    : `${fur ? `<path d="${fur.edge}"/>` : ""}<circle r="${fur?.radius ?? BODY}"/>`;
  const maskExtra = style.material === "mecha" ? `<path d="${MECHA_FACE}" fill="none" stroke="#000" stroke-width="2.2"/>` : "";
  return `<defs><mask id="${id}-eyes" maskUnits="userSpaceOnUse" x="-50" y="-50" width="100" height="100"><rect x="-50" y="-50" width="100" height="100" fill="#fff"/>${maskExtra}${EYE("#000").repeat(2)}</mask></defs>`
    + `<path data-line stroke="#000" stroke-width="1.6"/><g data-bot><g mask="url(#${id}-eyes)">${shape}</g></g>`;
}

const unit = (v: number) => Math.min(1, Math.max(0, v));

function* standardEyeAttrs(selector: string, i: number, x: number, y: number, turn: number, wide: number, high: number, lid: number, happy: number, closed: number): Generator<[string, number, string, string]> {
  yield [selector, i, "transform", `translate(${fixed(x)} ${fixed(y)}) rotate(${fixed(turn)}) scale(${fixed(wide)} ${fixed(high)})`];
  yield [`${selector}>rect`, i, "transform", `scale(1 ${fixed(lid)})`];
  yield [`${selector}>rect`, i, "opacity", fixed(unit(1 - Math.max(happy, closed) * 1.5))];
  yield [`${selector}>path:nth-of-type(1)`, i, "opacity", fixed(unit(happy * 1.4 - 0.3))];
  yield [`${selector}>path:nth-of-type(2)`, i, "opacity", fixed(unit(closed * 1.4 - 0.3))];
}

/** Everything about a pose that can be seen, as `[selector, index, attribute, value]`. */
function* attributes(pose: LogoPose, detail: "fine" | "coarse", material: LogoMaterial): Generator<[string, number | null, string, string]> {
  const fine = detail === "fine";
  yield ["[data-line]", null, "d", outlineOf(pose.lineX, pose.lineY, pose.lineW, fine ? 1 : 2)];
  if (fine && material === "fur") yield ["[data-fur]", 0, "d", lineFur(pose.lineX, pose.lineY, pose.lineW)];
  if (fine && (material === "metal" || material === "slime")) {
    const hiW = Float64Array.from(pose.lineW, (v) => v * (material === "metal" ? 0.34 : 0.38));
    yield ["[data-line-hi]", 0, "d", outlineOf(pose.lineX, pose.lineY, hiW, 2)];
  }
  if (fine && material === "mecha") {
    const coreW = Float64Array.from(pose.lineW, (v) => v * 0.28);
    yield ["[data-line-core]", 0, "d", outlineOf(pose.lineX, pose.lineY, coreW, 2)];
  }
  yield ["[data-spin]", 0, "transform", `rotate(${fixed(pose.spin)} 50 50)`];
  yield ["[data-glow]", 0, "opacity", fixed(pose.glow)];
  const k = Math.max(4, pose.r) / BODY;
  yield ["[data-bot]", 0, "transform", `translate(${fixed(pose.x)} ${fixed(pose.y)}) scale(${fixed(k * pose.sx)} ${fixed(k * pose.sy)})`];
  yield ["[data-shine]", 0, "fx", fixed(-7 - pose.yaw * (material === "metal" ? 13 : 9))];

  if (material === "metal") {
    yield ["[data-metal-grad]", 0, "x1", fixed(-14 - pose.yaw * 14)];
    yield ["[data-metal-grad]", 0, "y1", fixed(-28 - pose.pitch * 10)];
    yield ["[data-mhoriz]", 0, "transform", `translate(0 ${fixed(-pose.pitch * 5.2)}) rotate(${fixed(-pose.yaw * 14)})`];
    yield ["[data-spec]", 0, "transform", `translate(${fixed(-pose.yaw * 4.5)} ${fixed(-pose.pitch * 3.5)})`];
    if (fine) yield ["[data-glint]", 0, "transform", `rotate(24) translate(${fixed(pose.glint > 0 ? -56 + pose.glint * 124 : -56)} 0)`];
  } else if (material === "slime") {
    yield ["[data-spec]", 0, "transform", `translate(${fixed(-pose.yaw * 2.8)} ${fixed(-pose.pitch * 2.2)})`];
    if (fine) yield ["[data-bubbles]", 0, "transform", `translate(${fixed(-pose.yaw * 3.6)} ${fixed(-pose.pitch * 3)})`];
  } else if (material === "mecha") {
    yield ["[data-metal-grad]", 0, "fx", fixed(-11 - pose.yaw * 10)];
    yield ["[data-face-grad]", 0, "x1", fixed(-14 - pose.yaw * 10)];
    const aShell = pose.armorShell, aFace = pose.armorFace;
    const shellOp = fixed(unit(1 - Math.max(0, aShell - 0.72) * 3.6));
    yield ['[data-armor="top"]', 0, "transform", `translate(0 ${fixed(-aShell * 28)})`];
    yield ['[data-armor="top"]', 0, "opacity", shellOp];
    yield ['[data-armor="left"]', 0, "transform", `translate(${fixed(-aShell * 28)} ${fixed(aShell * 4)})`];
    yield ['[data-armor="left"]', 0, "opacity", shellOp];
    yield ['[data-armor="right"]', 0, "transform", `translate(${fixed(aShell * 28)} ${fixed(aShell * 4)})`];
    yield ['[data-armor="right"]', 0, "opacity", shellOp];
    yield ['[data-armor="chin"]', 0, "transform", `translate(0 ${fixed(aShell * 28)})`];
    yield ['[data-armor="chin"]', 0, "opacity", shellOp];
    const head = mechaHeadPose(pose.yaw, pose.pitch, pose.roll);
    yield ["[data-mecha-head]", 0, "transform", `translate(${fixed(head.tx)} ${fixed(head.ty)}) rotate(${fixed(head.deg)}) scale(${fixed(head.sx)} ${fixed(head.sy)})`];
    yield ["[data-visor-cavity]", 0, "opacity", fixed(unit(aFace * 2.5) * unit(1 - aShell * 2.2))];
    yield ['[data-armor="face"]', 0, "transform", `translate(0 ${fixed(-aFace * 42)})`];
    yield ['[data-armor="face"]', 0, "opacity", fixed(unit(1 - Math.max(0, aFace - 0.65) * 2.8))];
    yield ["[data-armor-sheen]", 0, "opacity", fixed(Math.max(0.15, unit(1 - aShell * 0.85)))];
    yield ["[data-spec]", 0, "transform", `translate(${fixed(-pose.yaw * 4)} ${fixed(-pose.pitch * 3)})`];
    yield ["[data-mflash]", 0, "opacity", fixed(Math.min(0.88, Math.max(0, pose.armorFlash)))];
    if (fine) yield ["[data-glint]", 0, "transform", `rotate(24) translate(${fixed(pose.glint > 0 ? -56 + pose.glint * 124 : -56)} 0)`];
  }

  const big = eyeGrowth(Math.max(4, pose.r), detail);
  const head = material === "mecha" ? mechaHeadPose(pose.yaw, pose.pitch, pose.roll) : null;
  const visorPower = Math.max(0.12, Math.min(1, pose.visorPower));
  for (const i of [0, 1]) {
    const p = eyePlace(i ? 1 : -1, pose), turn = p.tilt + (i ? -17 : 17) * pose.worry;
    const high = (big * (1 - Math.abs(pose.worry) * 0.2)) / Math.max(0.6, pose.sy / pose.sx);
    const lid = Math.max(0.06, i ? pose.eyeR : pose.eyeL);
    if (head) {
      yield* standardEyeAttrs("[data-inner-eye]", i, p.x, p.y, turn, p.wide * big, high, lid, pose.happy, pose.closed);
      const ex = (i ? 1 : -1) * 6.8 + head.eyeMicroX, ey = -1 + head.eyeMicroY;
      const localTurn = (i ? -17 : 17) * pose.worry;
      yield* standardEyeAttrs("[data-cavity-eye]", i, ex, ey, localTurn, big * 0.88, high * 0.88, lid, pose.happy, pose.closed);
      yield ["[data-eye]", i, "transform", `translate(${fixed(ex)} ${fixed(ey)}) rotate(${fixed(localTurn)}) scale(${fixed(big * 0.9)} ${fixed(high * 0.82)})`];
      yield ["[data-eye]>[data-mrect]", i, "transform", `scale(1 ${fixed(lid)})`];
      yield ["[data-eye]>[data-mrect]", i, "opacity", fixed(unit(1 - Math.max(pose.happy, pose.closed) * 1.5))];
      yield ["[data-eye] [data-ebloom]", i, "opacity", fixed(0.38 * visorPower)];
      yield ["[data-eye] [data-eglow]", i, "opacity", fixed(0.82 * visorPower)];
      yield ["[data-eye] [data-ecore]", i, "opacity", fixed(visorPower)];
      yield ["[data-eye]>path:nth-of-type(1)", i, "opacity", fixed(unit(pose.happy * 1.4 - 0.3) * 0.24)];
      yield ["[data-eye]>path:nth-of-type(2)", i, "opacity", fixed(unit(pose.happy * 1.4 - 0.3) * 0.55)];
      yield ["[data-eye]>path:nth-of-type(3)", i, "opacity", fixed(unit(pose.happy * 1.4 - 0.3))];
      yield ["[data-eye]>path:nth-of-type(4)", i, "opacity", fixed(unit(pose.closed * 1.4 - 0.3))];
      // Also support monochrome `logoStencil` where `[data-eye]` contains standard `<rect>` + 2 `<path>` elements.
      yield ["[data-eye]>rect", i, "transform", `scale(1 ${fixed(lid)})`];
      yield ["[data-eye]>rect", i, "opacity", fixed(unit(1 - Math.max(pose.happy, pose.closed) * 1.5))];
    } else {
      yield* standardEyeAttrs("[data-eye]", i, p.x, p.y, turn, p.wide * big, high, lid, pose.happy, pose.closed);
    }
  }
}

/** Returns a function that shows a pose in the drawing inside `svg`. */
export function logoPainter(svg: Element, detail: "fine" | "coarse", style: LogoStyle): (pose: LogoPose) => void {
  const paintFace = facePainter(svg, detail, style);
  const found = new Map<string, Element[]>(), shown = new Map<string, string>();
  return (pose) => {
    for (const [selector, index, name, value] of attributes(pose, detail, style.material)) {
      const key = `${selector}|${index}|${name}`;
      if (shown.get(key) === value) continue;
      shown.set(key, value);
      let nodes = found.get(selector);
      if (!nodes) found.set(selector, nodes = [...svg.querySelectorAll(selector)]);
      if (!nodes.length) continue;
      (index === null ? nodes : nodes.slice(index, index + 1)).forEach((node) => node.setAttribute(name, value));
    }
    paintFace(pose);
  };
}
