import { BOT_WHITE, memberTile, type BotLook, type BotShape } from "./botLook.ts";
import { eyeGrowth, eyePlace } from "./logoEyes.ts";
import { lineFur } from "./logoFur.ts";
import { fixed, frontOf, outlineOf } from "./logoLine.ts";
import { logoShades } from "./logoShades.ts";
import { DEFAULT_LOGO, type Drawn } from "./logoStyle.ts";
import { softBody, type SoftBody } from "./softBody.ts";
import { crossingLine, FRONT_SHADE, glowingLine, SOFT_RADIUS, softBodyLayers, softFilter, tile } from "./softParts.ts";
import { luminance, mix } from "./themeColors.ts";
import { restingPose } from "./zenoLogoMotion.ts";

interface Figure {
  /** How far the top and the bottom of the body are from its middle, in the units of its picture. */
  top: number; low: number;
  /** The radius with which it fills a tile of 100. */
  r: number;
  /** Its outline, for a computer that cannot draw the picture. */
  plain: string;
}
const ROUND = "M0 27C-18 27-27 15-27 2C-27-13-15-26 0-26C15-26 27-13 27 2C27 15 18 27 0 27Z";
const figure = (top: number, r: number, more = "", low = 0.54): Figure => ({ top, low, r, plain: (more && `<path d="${more}"/>`) + `<path d="${ROUND}"/>` });
const FIGURES: Record<BotShape, Figure> = {
  plain: figure(0.55, 35),
  bear: figure(0.68, 33, "M-17-12A10 10 0 1 1-17-32A10 10 0 1 1-17-12ZM17-12A10 10 0 1 1 17-32A10 10 0 1 1 17-12Z"),
  cat: figure(0.8, 31.5, "M-25-4L-23-36L-5-22ZM25-4L23-36L5-22Z"),
  bunny: figure(1.12, 26.5, "M-16-18C-26-34-22-52-15-52C-8-52-4-36-4-20ZM16-18C26-34 22-52 15-52C8-52 4-36 4-20Z"),
  sprout: figure(1.02, 27.5, "M0-22C-18-22-22-36-20-44C-6-44 0-36 0-22ZM0-22C0-38 8-48 22-48C24-38 16-24 0-22Z"),
  curl: figure(0.88, 30, "M-14-20C-6-32-8-42-10-44C2-44 12-34 12-20Z"),
  drop: figure(0.84, 31, "M-24-6C-24-26-12-30-14-44C4-40 20-26 24-6Z", 0.64),
};

/** Bots look up to the right, as Zeno does at rest. */
const LOOK = restingPose(DEFAULT_LOGO);
const PLAIN = FIGURES.plain.r;
/** A lead without a line of its own has that of the standard logo, a little thinner. */
const LEAD: Drawn = { line: { ...DEFAULT_LOGO.line, widths: DEFAULT_LOGO.line.widths.map((w) => w * 0.9) }, bot: { x: 54.5, y: 49, r: PLAIN * 0.79 } };
const MEMBER_PLACE = { x: 50, y: 51.5, r: PLAIN };
/** The line of a lead and where its body stands. */
export const drawnOf = (look: BotLook): Drawn => look.drawn ?? LEAD;

/** The colours of a bot's tile and body. */
const colorsOf = ({ color, lead, skin = BOT_WHITE.skin }: BotLook, night: boolean) => {
  const { tile: full } = logoShades({ ...DEFAULT_LOGO, tile: color });
  return lead ? { skin, ground: [full.start, full.mid, full.end] as [string, string, string] } : { skin: color, ground: memberTile(color, night) };
};

/** The body of a bot as a picture; null: this computer cannot draw it. */
export function botBody(look: BotLook, detail: "fine" | "coarse", night: boolean): SoftBody | null {
  const { skin, ground } = colorsOf(look, night);
  return softBody({ shape: look.shape, material: look.material, skin, tile: ground[1] }, detail);
}

/** The line of a lead as SVG text: what lies behind its body and what passes in front of it. */
function leadLine({ color, material, ink = BOT_WHITE.ink }: BotLook, { line }: Drawn, id: string, detail: "fine" | "coarse"): { behind: string; before: string } {
  const all = [Float64Array.from(line.points, (p) => p[0]), Float64Array.from(line.points, (p) => p[1]), Float64Array.from(line.widths)] as const;
  const step = detail === "fine" ? 1 : 2;
  const hairs = (part: readonly [Float64Array, Float64Array, Float64Array]) => (material === "fur" && detail === "fine" ? `<path d="${lineFur(...part)}" fill="${ink}"/>` : "");
  const behind = glowingLine(id, ink, mix(ink, color, 0.25), detail, outlineOf(...all, step)) + hairs(all);
  if (!line.front) return { behind, before: "" };
  const part = frontOf(line.front, ...all), shade = frontOf(line.front, ...all, (line.front[1] - line.front[0]) * FRONT_SHADE);
  return { behind, before: crossingLine(id, ink, mix(color, "#000000", 0.62), detail, outlineOf(...part, step), outlineOf(...shade, 2)) + hairs(part) };
}

/** What goes inside `<svg viewBox="0 0 100 100">`. `id` must be the bot's own on the page; `picture` is that of `botBody`. */
export function botMarkup(look: BotLook, id: string, detail: "fine" | "coarse", night: boolean, picture: string | null): string {
  const { skin, ground } = colorsOf(look, night), { top, low, r: full, plain } = FIGURES[look.shape], lead = Boolean(look.lead);
  const place = look.drawn?.bot ?? (lead ? LEAD.bot : MEMBER_PLACE);
  const r = place.r * (full / PLAIN), y = place.y + ((top - low) / 2) * (r / 0.575);
  const body = softBodyLayers(id, picture, {
    shadow: mix(look.color, "#000000", 0.66), deep: lead || night ? 0.62 : 0.42, low, plain,
    skin: [mix(skin, "#ffffff", 0.5), skin, mix(skin, "#000000", 0.08), mix(skin, "#000000", 0.18)],
  });
  const eye = luminance(skin) > 0.3 ? "#17161a" : "#fffaf0", big = eyeGrowth(r, detail), down = look.shape === "drop" ? 6 : 0;
  const eyes = ([-1, 1] as const).map((side) => {
    const at = eyePlace(side, LOOK);
    return `<rect x="-4.4" y="-9.5" width="8.8" height="19" rx="4.4" fill="${eye}" transform="translate(${fixed(at.x)} ${fixed(at.y + down)}) rotate(${fixed(at.tilt)}) scale(${fixed(at.wide * big)} ${fixed(big)})"/>`;
  }).join("");
  const line = lead ? leadLine(look, drawnOf(look), id, detail) : { behind: "", before: "" };
  return tile(
    id, ground, body.defs + (lead && detail === "fine" ? softFilter(id) : ""),
    `${line.behind}<g transform="translate(${fixed(place.x)} ${fixed(y)}) scale(${fixed(r / SOFT_RADIUS)})">${body.layers}${eyes}</g>${line.before}`,
    lead || night ? undefined : [look.color, 0.2],
  );
}
