import { LINE_POINTS, lineOf, resample, type Line, type Point } from "./logoLine.ts";
import { STANDARD_COLOR } from "./themeColors.ts";

export type LogoMaterial = "fur" | "smooth" | "metal" | "slime" | "mecha";
export type LogoPersonality = "classic" | "lively" | "quiet" | "tsundere";

export const MATERIAL_KEYS: readonly LogoMaterial[] = ["smooth", "fur", "metal", "slime", "mecha"];
export const PERSONALITY_KEYS: readonly LogoPersonality[] = ["classic", "lively", "quiet", "tsundere"];

/** A line, and where the body stands next to it. */
export interface Drawn { line: Line; bot: { x: number; y: number; r: number } }

/** What the owner chose for their Zeno. Kept and passed on as one short text, see `encodeLogo`. */
export interface LogoStyle extends Drawn {
  /** `#rrggbb`. The tile is also the theme colour of the console, see `themeColors`. */
  tile: string;
  ink: string;
  skin: string;
  material: LogoMaterial;
  personality: LogoPersonality;
}

/** The colours offered at once; any other comes from the palette. */
export const TILE_COLORS = { vermilion: STANDARD_COLOR, ink: "#1a1d22", emerald: "#0d8a62", cobalt: "#2059dd", paper: "#efe8da" } as const;
export const INK_COLORS = { white: "#ffffff", ink: "#1b1c21", vermilion: "#e5391d" } as const;
export const SKIN_COLORS = { white: "#fffdfa", cream: "#ffe6b8", gold: "#f4ca6c", coal: "#2a2c33" } as const;

/** An arc around x y, from one angle to another in degrees; `squeezed` and `tilt` make it a ring seen from the side. */
function arc(x: number, y: number, r: number, from: number, to: number, squeezed = 1, tilt = 0): string {
  const turn = (tilt * Math.PI) / 180;
  return Array.from({ length: 121 }, (_, i) => {
    const a = ((from + (i / 120) * (to - from)) * Math.PI) / 180, px = r * Math.cos(a), py = r * squeezed * Math.sin(a);
    return `${i ? "L" : "M"}${x + px * Math.cos(turn) - py * Math.sin(turn)} ${y + px * Math.sin(turn) + py * Math.cos(turn)}`;
  }).join("");
}
/** From 0 to 1 between `a` and `b`, without a corner. */
const rise = (a: number, b: number, at: number) => { const t = Math.min(1, Math.max(0, (at - a) / (b - a))); return t * t * (3 - 2 * t); };

const WHITE = { ink: INK_COLORS.white, skin: SKIN_COLORS.white };
const BASE = { material: "smooth" as LogoMaterial, personality: "classic" as LogoPersonality };

export type LogoPreset = "crescent" | "mecha" | "sprout" | "surf" | "planet" | "note";
export const LOGO_PRESETS: Record<LogoPreset, LogoStyle> = {
  crescent: { line: lineOf(arc(50.4, 49.6, 35.6, 226, 30), 6.6, true), bot: { x: 52.5, y: 47.5, r: 27.5 }, tile: STANDARD_COLOR, ...WHITE, ...BASE },
  mecha: { line: lineOf(arc(50, 50, 37.2, 218, -38), 5.4, true), bot: { x: 50, y: 50, r: 26.8 }, tile: "#161b26", ink: "#7be8ff", skin: SKIN_COLORS.gold, material: "mecha", personality: "classic" },
  sprout: { line: lineOf("M50 44C51 34 51 27 49 21C44 8 27 6 23 13C25 25 40 28 49 21C54 8 70 4 77 10C76 23 60 27 50 22", 5.2), bot: { x: 50, y: 62, r: 24 }, tile: TILE_COLORS.emerald, ...WHITE, ...BASE },
  surf: { line: lineOf("M8 80C20 80 26 66 40 67C56 68 58 86 74 84C86 82 90 70 82 65C76 62 71 67 74 72", 8.6, true), bot: { x: 40, y: 37, r: 24 }, tile: TILE_COLORS.cobalt, ...WHITE, ...BASE },
  // The bot is the planet: the ring starts behind it and passes in front of it.
  planet: { line: { ...lineOf(arc(50, 50, 44, -90, 270, 0.42, -28), (at) => 5 - 1.6 * Math.cos(2 * Math.PI * at)), front: [0.25, 0.75] }, bot: { x: 50, y: 50, r: 25 }, tile: "#4c40c6", ink: "#ffcb66", skin: SKIN_COLORS.white, ...BASE },
  // The bot is the head of the note.
  note: { line: lineOf("M59 68L59 13C61 27 71 30 78 38C85 47 83 57 76 66", (at) => 6.4 + 4.2 * rise(0.46, 0.62, at) - 9.4 * rise(0.66, 1, at)), bot: { x: 39, y: 66, r: 22.5 }, tile: "#ee5a97", ...WHITE, ...BASE },
};
export const PRESET_KEYS = Object.keys(LOGO_PRESETS) as LogoPreset[];
export const DEFAULT_LOGO = LOGO_PRESETS.crescent;

// Stable wire indices: 0 = smooth, 1 = fur (matching z2's 0/1!), 2 = metal, 3 = slime, 4 = mecha.
const MAT_CODE: readonly LogoMaterial[] = ["smooth", "fur", "metal", "slime", "mecha"];
const PERS_CODE: readonly LogoPersonality[] = ["classic", "lively", "quiet", "tsundere"];

// `z3-` + tile, ink, skin + 2-char material/personality code + bot + 48 points + 16 widths.
// Legacy `z2-` (single 0/1 fur digit, implicit `classic` personality) is decoded seamlessly.
const KEPT_POINTS = 48, KEPT_WIDTHS = 16;
/** What `writeDrawn` writes, as part of a pattern. */
export const DRAWN_FORM = `([0-9a-z]{6}-[0-9a-z]{${KEPT_POINTS * 4}}-[0-9a-z]{${KEPT_WIDTHS * 2}})`;
const FORM_V2 = new RegExp(`^z2-([0-9a-f]{6})-([0-9a-f]{6})-([0-9a-f]{6})-([01])-${DRAWN_FORM}$`);
const FORM_V3 = new RegExp(`^z3-([0-9a-f]{6})-([0-9a-f]{6})-([0-9a-f]{6})-([0-4])([0-3])-${DRAWN_FORM}$`);
const digits = (v: number) => Math.round(Math.min(100, Math.max(0, v)) * 12.95).toString(36).padStart(2, "0");
const numbers = (s: string) => (s.match(/../g) ?? []).map((p) => parseInt(p, 36) / 12.95);

/** Written down anew, a line would change a little each time: one that was read keeps its text. */
const lineTexts = new WeakMap<Line, string>();
function writeLine(line: Line): string {
  let text = lineTexts.get(line);
  if (!text) {
    const widths = resample(line.widths.map((w, i): Point => [i, w]), KEPT_WIDTHS).map((p) => digits(p[1])).join("");
    const points = resample(line.points, KEPT_POINTS).map((p) => digits(p[0]) + digits(p[1])).join("");
    lineTexts.set(line, text = `${points}-${widths}`);
  }
  return text;
}

export const writeDrawn = ({ line, bot }: Drawn): string => `${digits(bot.x)}${digits(bot.y)}${digits(bot.r)}-${writeLine(line)}`;

export function encodeLogo({ tile, ink, skin, material, personality, ...drawn }: LogoStyle): string {
  const colors = [tile, ink, skin].map((color) => color.replace("#", "")).join("-");
  const m = Math.max(0, MAT_CODE.indexOf(material));
  const p = Math.max(0, PERS_CODE.indexOf(personality));
  return `z3-${colors}-${m}${p}-${writeDrawn(drawn)}`;
}

const presetLines = new Map(PRESET_KEYS.map((key) => [writeLine(LOGO_PRESETS[key].line), LOGO_PRESETS[key].line]));

const presetTexts = new Map(PRESET_KEYS.map((key) => [encodeLogo(LOGO_PRESETS[key]), key]));
/** Which ready-made look this is, whatever its personality; null: it was changed or drawn. */
export const presetOf = (look: LogoStyle): LogoPreset | null => presetTexts.get(encodeLogo({ ...look, personality: "classic" })) ?? null;

/** `text` has the form `DRAWN_FORM`. null: the body has no useful size. */
export function readDrawn(text: string): Drawn | null {
  const [place, pointsText, widthsText] = text.split("-") as [string, string, string];
  const [x, y, r] = numbers(place) as [number, number, number], flat = numbers(pointsText), thick = numbers(widthsText);
  if (r < 5 || r > 40) return null;
  const bot = { x, y, r }, kept = `${pointsText}-${widthsText}`, preset = presetLines.get(kept);
  if (preset) return { line: preset, bot };
  const points = resample(Array.from({ length: KEPT_POINTS }, (_, i): Point => [flat[i * 2]!, flat[i * 2 + 1]!]));
  const widths = Array.from({ length: LINE_POINTS }, (_, i) => {
    const at = (i / (LINE_POINTS - 1)) * (KEPT_WIDTHS - 1), k = Math.min(KEPT_WIDTHS - 2, Math.floor(at));
    return Math.min(16, thick[k]! + (thick[k + 1]! - thick[k]!) * (at - k));
  });
  const line = { points, widths };
  lineTexts.set(line, kept);
  return { line, bot };
}

/** null: not a logo, or one of a later version. */
export function decodeLogo(text: string | null | undefined): LogoStyle | null {
  const raw = text ?? "", v3 = FORM_V3.exec(raw), found = v3 ?? FORM_V2.exec(raw);
  const drawn = found && readDrawn(found.at(-1)!);
  if (!drawn) return null;
  const [, tile, ink, skin] = found;
  return {
    ...drawn, tile: `#${tile}`, ink: `#${ink}`, skin: `#${skin}`,
    material: v3 ? MAT_CODE[Number(v3[4])]! : found[4] === "1" ? "fur" : "smooth",
    personality: v3 ? PERS_CODE[Number(v3[5])]! : "classic",
  };
}
