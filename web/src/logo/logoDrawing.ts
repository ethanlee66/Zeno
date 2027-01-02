import { eyeGrowth, eyePlace } from "./logoEyes.ts";
import { facePainter } from "./logoFaces.ts";
import { BODY, furOutline, lineFur } from "./logoFur.ts";
import { fixed, outlineOf } from "./logoLine.ts";
import {
  MECHA_FACE, MECHA_FACE_GLOSS, MECHA_FACE_JAW, MECHA_SHELLS,
  MECHA_CRESCENT, SLIME_BODY, mechaHeadPose,
} from "./logoMaterials.ts";
import { logoShades } from "./logoShades.ts";
import type { LogoStyle } from "./logoStyle.ts";
import { softBody, type SoftBody } from "./softBody.ts";
import { glowingLine, softBodyLayers, softFilter, stops, tile } from "./softParts.ts";
import { mix } from "./themeColors.ts";
import type { LogoPose } from "./zenoLogoMotion";

/** Draws a logo as SVG text, and moves the parts of one that is on the page. */

const WHITE = "#ffffff", BLACK = "#000000";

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

/** `front`: the part of the line that passes in front of the body. */
interface Layers { defs: string; line: string; body: string; front: string }

/** A suit of armour that opens: its parts move on their own, so it is drawn with gradients. */
function mechaLayers(style: LogoStyle, id: string, fine: boolean): Layers {
  const { tile: t, pale, mecha: m } = logoShades(style), radius = BODY;
  const url = (part: string) => `url(#${id}-${part})`;
  const lineDefs = `<linearGradient id="${id}-ink" x1="14" y1="10" x2="86" y2="90" gradientUnits="userSpaceOnUse">${stops([[0, mix(style.ink, WHITE, 0.45)], [0.5, style.ink], [1, mix(style.ink, m.arc, 0.35)]])}</linearGradient>`;
  const line = (fine ? `<path data-line fill="${style.ink}" fill-opacity=".34" filter="${url("soft")}"/>` : "")
    + `<path data-line fill="${url("ink")}" fill-opacity=".92"/>`
    + (fine ? `<path data-line-core fill="${WHITE}" fill-opacity=".82"/>` : "");
  const front = `<path data-front fill="${url("ink")}"/>${fine ? `<path data-front-core fill="${WHITE}" fill-opacity=".82"/>` : ""}`;
  const defs = lineDefs + `<clipPath id="${id}-mclip"><circle r="${radius}"/></clipPath>`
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
    : `<circle cy="3.5" r="${radius + 4.5}" fill="${url("under")}"/>`;
  const innerEyes = EYE(m.innerEye, "data-inner-eye").repeat(2);
  const cavityEyes = EYE(m.innerEye, "data-cavity-eye").repeat(2);
  const body = shadow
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
    + MECHA_EYE(m.arc, m.arcCore).repeat(2) + `</g></g>`
    + `<g data-armor-sheen><circle r="${radius}" fill="${url("dome")}"/><path data-spec d="${MECHA_CRESCENT}" fill="${url("mcresc")}"/>`
    + (fine ? `<ellipse cx="-11.5" cy="-16.2" rx="3.8" ry="1.8" transform="rotate(-26 -11.5 -16.2)" fill="${WHITE}" fill-opacity=".62"/><rect data-glint x="-52" y="-36" width="24" height="72" transform="rotate(24) translate(-56 0)" fill="${url("glint")}"/>` : "")
    + `</g></g><circle r="${radius - 0.55}" fill="none" stroke="${WHITE}" stroke-opacity=".26" stroke-width="${fine ? 1.05 : 1.3}"/>`;
  return { defs: defs + (fine ? softFilter(id) : `<radialGradient id="${id}-under" cx="0" cy="3.5" r="${radius + 4.5}" gradientUnits="userSpaceOnUse"><stop offset=".68" stop-color="${t.shadow}" stop-opacity="${pale ? 0.24 : 0.36}"/><stop offset="1" stop-color="${t.shadow}" stop-opacity="0"/></radialGradient>`), line, body, front };
}

function softLayers(style: LogoStyle, id: string, detail: "fine" | "coarse", picture: string | null): Layers {
  const { tile: t, pale, ink, skin, eye } = logoShades(style), fine = detail === "fine", fill = `url(#${id}-ink)`;
  const { defs, layers } = softBodyLayers(id, picture, { shadow: t.shadow, deep: pale ? 0.42 : 0.62, skin });
  return {
    defs: `<linearGradient id="${id}-ink" x1="20" y1="14" x2="80" y2="88" gradientUnits="userSpaceOnUse">${stops([[0, ink[0]], [1, ink[1]]])}</linearGradient>${fine ? softFilter(id) : ""}${defs}`,
    line: glowingLine(id, fill, mix(style.ink, t.mid, 0.25), detail) + (style.material === "fur" && fine ? `<path data-fur fill="${fill}"/>` : ""),
    front: (fine ? `<path data-front-shade fill="${t.shadow}" fill-opacity=".34" transform="translate(0 1.4)" filter="url(#${id}-soft)"/>` : "")
      + `<path data-front fill="${fill}"/>${style.material === "fur" && fine ? `<path data-front-fur fill="${fill}"/>` : ""}`,
    body: `${layers}${EYE(eye).repeat(2)}<g data-face="${id}"/>`,
  };
}

/** The body of a logo as a picture; null: the material has none, or this computer cannot draw it. */
export const logoBody = ({ material, skin, tile }: LogoStyle, detail: "fine" | "coarse"): SoftBody | null =>
  (material === "mecha" ? null : softBody({ shape: "plain", material, skin, tile }, detail));

/** What goes inside `<svg viewBox="0 0 100 100">`. `id` must be the logo's own on the page; `picture` is that of `logoBody`. */
export function logoMarkup(style: LogoStyle, id: string, detail: "fine" | "coarse", picture: string | null = null): string {
  const { tile: t } = logoShades(style);
  const { defs, line, body, front } = style.material === "mecha" ? mechaLayers(style, id, detail === "fine") : softLayers(style, id, detail, picture);
  return tile(
    id, [t.start, t.mid, t.end],
    `<radialGradient id="${id}-glow" cx="34" cy="66" r="46" gradientUnits="userSpaceOnUse">${stops([[0, t.glow], [1, t.glow, 0]])}</radialGradient>${defs}`,
    `<circle data-glow cx="34" cy="66" r="46" fill="url(#${id}-glow)"/><g data-spin>${line}</g><g data-bot>${body}</g>${style.line.front ? `<g data-spin>${front}</g>` : ""}`,
  );
}

/** The same bot in one colour, for the menu bar. The eyes are holes. */
export function logoStencil(style: LogoStyle, id: string): string {
  const fur = style.material === "fur" ? furOutline() : null;
  const shape = style.material === "slime"
    ? `<path d="${SLIME_BODY}"/>`
    : `${fur ? `<path d="${fur.edge}"/>` : ""}<circle r="${fur?.radius ?? BODY}"/>`;
  const maskExtra = style.material === "mecha" ? `<path d="${MECHA_FACE}" fill="none" stroke="#000" stroke-width="2.2"/>` : "";
  // All in one colour: a gap sets the line off where it passes in front.
  const gap = style.line.front ? `<mask id="${id}-gap" maskUnits="userSpaceOnUse" width="100" height="100"><rect width="100" height="100" fill="#fff"/><path data-front stroke="#000" stroke-width="6"/></mask>` : "";
  const bot = `<g data-bot><g mask="url(#${id}-eyes)">${shape}</g></g>`;
  return `<defs>${gap}<mask id="${id}-eyes" maskUnits="userSpaceOnUse" x="-50" y="-50" width="100" height="100"><rect x="-50" y="-50" width="100" height="100" fill="#fff"/>${maskExtra}${EYE("#000").repeat(2)}</mask></defs>`
    + `<path data-line stroke="#000" stroke-width="1.6"/>${gap ? `<g mask="url(#${id}-gap)">${bot}</g><path data-front stroke="#000" stroke-width="1.6"/>` : bot}`;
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
function* attributes(pose: LogoPose, detail: "fine" | "coarse", { material, line }: LogoStyle): Generator<[string, number | null, string, string]> {
  const fine = detail === "fine";
  yield ["[data-line]", null, "d", outlineOf(pose.lineX, pose.lineY, pose.lineW, fine ? 1 : 2)];
  if (fine && material === "fur") yield ["[data-fur]", 0, "d", lineFur(pose.lineX, pose.lineY, pose.lineW)];
  if (fine && material === "mecha") {
    const coreW = Float64Array.from(pose.lineW, (v) => v * 0.28);
    yield ["[data-line-core]", 0, "d", outlineOf(pose.lineX, pose.lineY, coreW, 2)];
  }
  if (line.front) {
    const [from, to] = line.front, last = pose.lineX.length - 1;
    const part = (left: number) => { const a = Math.round((from + left) * last), b = Math.round((to - left) * last) + 1; return [pose.lineX.subarray(a, b), pose.lineY.subarray(a, b), pose.lineW.subarray(a, b)] as const; };
    yield ["[data-front]", null, "d", outlineOf(...part(0), fine ? 1 : 2)];
    if (fine && material !== "mecha") {
      // Its shade falls on the bot, so there is none while the line is a sign somewhere else.
      const middle = Math.round(((from + to) / 2) * last), away = Math.hypot(pose.lineX[middle]! - pose.x, pose.lineY[middle]! - pose.y);
      yield ["[data-front-shade]", 0, "d", outlineOf(...part((to - from) * 0.27), 2)];
      yield ["[data-front-shade]", 0, "opacity", fixed(unit((pose.r - away) / 4))];
    }
    if (fine && material === "fur") yield ["[data-front-fur]", 0, "d", lineFur(...part(0))];
    if (fine && material === "mecha") { const [x, y, w] = part(0); yield ["[data-front-core]", 0, "d", outlineOf(x, y, w.map((v) => v * 0.28), 2)]; }
  }
  yield ["[data-spin]", null, "transform", `rotate(${fixed(pose.spin)} 50 50)`];
  yield ["[data-glow]", 0, "opacity", fixed(pose.glow)];
  const k = Math.max(4, pose.r) / BODY;
  yield ["[data-bot]", 0, "transform", `translate(${fixed(pose.x)} ${fixed(pose.y)}) scale(${fixed(k * pose.sx)} ${fixed(k * pose.sy)})`];
  if (material === "mecha") {
    yield ["[data-shine]", 0, "fx", fixed(-7 - pose.yaw * 9)];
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
    for (const [selector, index, name, value] of attributes(pose, detail, style)) {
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
