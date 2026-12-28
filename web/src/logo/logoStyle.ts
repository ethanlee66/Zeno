import { LINE_POINTS, lineOf, resample, type Line, type Point } from "./logoLine";

/** What the owner chose for their Zeno. Kept and passed on as one short text, see `encodeLogo`. */
export interface LogoStyle {
  line: Line;
  bot: { x: number; y: number; r: number };
  tile: LogoTile; ink: LogoInk; skin: LogoSkin;
  furry: boolean;
}

/** `accent` follows the accent colour of the console. */
export const LOGO_TILES = { accent: "", vermilion: "#ef4023", ink: "#1a1d22", emerald: "#0d8a62", cobalt: "#2059dd", honey: "#ee930f", rose: "#e9a2b2", mist: "#a9c5d8", paper: "#efe8da" } as const;
export const LOGO_INKS = { white: "#ffffff", cream: "#f6e3bd", ink: "#1b1c21", vermilion: "#e5391d", pine: "#12805d", indigo: "#2f59c4" } as const;
export const LOGO_SKINS = { white: "#fffdfa", cream: "#ffe6b8", peach: "#ffc9b4", mint: "#bdebd8", sky: "#c2dbff", coal: "#2a2c33" } as const;
export type LogoTile = keyof typeof LOGO_TILES;
export type LogoInk = keyof typeof LOGO_INKS;
export type LogoSkin = keyof typeof LOGO_SKINS;
export const TILE_KEYS = Object.keys(LOGO_TILES) as LogoTile[];
export const INK_KEYS = Object.keys(LOGO_INKS) as LogoInk[];
export const SKIN_KEYS = Object.keys(LOGO_SKINS) as LogoSkin[];
/** Pale tiles get a lighter gradient and shadow. */
export const PALE_TILES: ReadonlySet<LogoTile> = new Set(["rose", "mist", "paper"]);

const crescent = (() => {
  let d = "";
  for (let i = 0; i <= 80; i++) {
    const a = ((226 - (i / 80) * 196) * Math.PI) / 180;
    d += `${i ? "L" : "M"}${50.4 + 35.6 * Math.cos(a)} ${49.6 + 35.6 * Math.sin(a)}`;
  }
  return d;
})();

export type LogoPreset = "crescent" | "sprout" | "surf" | "swing" | "heart";
export const LOGO_PRESETS: Record<LogoPreset, LogoStyle> = {
  crescent: { line: lineOf(crescent, 6.6, true), bot: { x: 52.5, y: 47.5, r: 27.5 }, tile: "accent", ink: "white", skin: "white", furry: true },
  sprout: { line: lineOf("M50 44C51 34 51 27 49 21C44 8 27 6 23 13C25 25 40 28 49 21C54 8 70 4 77 10C76 23 60 27 50 22", 5.2), bot: { x: 50, y: 62, r: 24 }, tile: "emerald", ink: "white", skin: "white", furry: true },
  surf: { line: lineOf("M8 80C20 80 26 66 40 67C56 68 58 86 74 84C86 82 90 70 82 65C76 62 71 67 74 72", 8.6, true), bot: { x: 40, y: 37, r: 24 }, tile: "cobalt", ink: "white", skin: "white", furry: true },
  swing: { line: lineOf("M21 8L27 72C38 84 64 84 75 72L81 8", 5), bot: { x: 51, y: 51, r: 22.5 }, tile: "mist", ink: "indigo", skin: "white", furry: true },
  heart: { line: lineOf("M52 87C6 58 4 18 30 14C44 12 50 24 50 31C52 16 66 9 80 17C98 30 86 62 60 81", 8.6, true), bot: { x: 49.5, y: 50, r: 20 }, tile: "rose", ink: "white", skin: "white", furry: true },
};
export const PRESET_KEYS = Object.keys(LOGO_PRESETS) as LogoPreset[];
export const DEFAULT_LOGO = LOGO_PRESETS.crescent;

// `z1-` + tile, ink, skin and fur as digits + `-` + bot + `-` + 48 points of two numbers + `-` + 16 widths; two base-36 digits a number.
const KEPT_POINTS = 48, KEPT_WIDTHS = 16;
const FORM = new RegExp(`^z1-(\\d)(\\d)(\\d)([01])-([0-9a-z]{6})-([0-9a-z]{${KEPT_POINTS * 4}})-([0-9a-z]{${KEPT_WIDTHS * 2}})$`);
const digits = (v: number) => Math.round(Math.min(100, Math.max(0, v)) * 12.95).toString(36).padStart(2, "0");
const numbers = (s: string) => (s.match(/../g) ?? []).map((p) => parseInt(p, 36) / 12.95);

export function encodeLogo({ line, bot, tile, ink, skin, furry }: LogoStyle): string {
  const widths = resample(line.widths.map((w, i): Point => [i, w]), KEPT_WIDTHS).map((p) => digits(p[1])).join("");
  const points = resample(line.points, KEPT_POINTS).map((p) => digits(p[0]) + digits(p[1])).join("");
  return `z1-${TILE_KEYS.indexOf(tile)}${INK_KEYS.indexOf(ink)}${SKIN_KEYS.indexOf(skin)}${furry ? 1 : 0}-${digits(bot.x)}${digits(bot.y)}${digits(bot.r)}-${points}-${widths}`;
}

/** The part of the text that stands for the line. */
const lineText = (text: string) => text.slice(text.indexOf("-", 8));
const presetLines = new Map(PRESET_KEYS.map((key) => [lineText(encodeLogo(LOGO_PRESETS[key])), LOGO_PRESETS[key].line]));

/** null: not a logo, or one of a later version. */
export function decodeLogo(text: string | null | undefined): LogoStyle | null {
  const m = FORM.exec(text ?? "");
  if (!m) return null;
  const tile = TILE_KEYS[Number(m[1])], ink = INK_KEYS[Number(m[2])], skin = SKIN_KEYS[Number(m[3])];
  if (!tile || !ink || !skin) return null;
  const [x, y, r] = numbers(m[5]!) as [number, number, number], flat = numbers(m[6]!), kept = numbers(m[7]!);
  if (r < 5 || r > 40) return null;
  const look = { bot: { x, y, r }, tile, ink, skin, furry: m[4] === "1" };
  const preset = presetLines.get(lineText(m[0]));
  if (preset) return { line: preset, ...look };
  const points = resample(Array.from({ length: KEPT_POINTS }, (_, i): Point => [flat[i * 2]!, flat[i * 2 + 1]!]));
  const widths = Array.from({ length: LINE_POINTS }, (_, i) => {
    const at = (i / (LINE_POINTS - 1)) * (KEPT_WIDTHS - 1), k = Math.min(KEPT_WIDTHS - 2, Math.floor(at));
    return Math.min(16, kept[k]! + (kept[k + 1]! - kept[k]!) * (at - k));
  });
  return { line: { points, widths }, ...look };
}

