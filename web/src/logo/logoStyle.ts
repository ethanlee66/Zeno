import { STANDARD_COLOR } from "../utils/themeColors";
import { LINE_POINTS, lineOf, resample, type Line, type Point } from "./logoLine";

/** What the owner chose for their Zeno. Kept and passed on as one short text, see `encodeLogo`. */
export interface LogoStyle {
  line: Line;
  bot: { x: number; y: number; r: number };
  /** `#rrggbb`. The tile is also the theme colour of the console, see `themeColors`. */
  tile: string; ink: string; skin: string;
  furry: boolean;
}

/** The colours offered at once; any other comes from the palette. */
export const TILE_COLORS = { vermilion: STANDARD_COLOR, ink: "#1a1d22", emerald: "#0d8a62", cobalt: "#2059dd", paper: "#efe8da" } as const;
export const INK_COLORS = { white: "#ffffff", ink: "#1b1c21", vermilion: "#e5391d" } as const;
export const SKIN_COLORS = { white: "#fffdfa", cream: "#ffe6b8", coal: "#2a2c33" } as const;

const crescent = (() => {
  let d = "";
  for (let i = 0; i <= 80; i++) {
    const a = ((226 - (i / 80) * 196) * Math.PI) / 180;
    d += `${i ? "L" : "M"}${50.4 + 35.6 * Math.cos(a)} ${49.6 + 35.6 * Math.sin(a)}`;
  }
  return d;
})();

const WHITE = { ink: INK_COLORS.white, skin: SKIN_COLORS.white };
export type LogoPreset = "crescent" | "sprout" | "surf" | "swing" | "heart";
export const LOGO_PRESETS: Record<LogoPreset, LogoStyle> = {
  crescent: { line: lineOf(crescent, 6.6, true), bot: { x: 52.5, y: 47.5, r: 27.5 }, tile: STANDARD_COLOR, ...WHITE, furry: true },
  sprout: { line: lineOf("M50 44C51 34 51 27 49 21C44 8 27 6 23 13C25 25 40 28 49 21C54 8 70 4 77 10C76 23 60 27 50 22", 5.2), bot: { x: 50, y: 62, r: 24 }, tile: TILE_COLORS.emerald, ...WHITE, furry: true },
  surf: { line: lineOf("M8 80C20 80 26 66 40 67C56 68 58 86 74 84C86 82 90 70 82 65C76 62 71 67 74 72", 8.6, true), bot: { x: 40, y: 37, r: 24 }, tile: TILE_COLORS.cobalt, ...WHITE, furry: true },
  swing: { line: lineOf("M21 8L27 72C38 84 64 84 75 72L81 8", 5), bot: { x: 51, y: 51, r: 22.5 }, tile: "#a9c5d8", ink: "#2f59c4", skin: SKIN_COLORS.white, furry: true },
  heart: { line: lineOf("M52 87C6 58 4 18 30 14C44 12 50 24 50 31C52 16 66 9 80 17C98 30 86 62 60 81", 8.6, true), bot: { x: 49.5, y: 50, r: 20 }, tile: "#e9a2b2", ...WHITE, furry: true },
};
export const PRESET_KEYS = Object.keys(LOGO_PRESETS) as LogoPreset[];
export const DEFAULT_LOGO = LOGO_PRESETS.crescent;

// `z2-` + tile, ink and skin + fur as a digit + bot + 48 points of two numbers + 16 widths, with `-` between; two base-36 digits a number.
const KEPT_POINTS = 48, KEPT_WIDTHS = 16;
const FORM = new RegExp(`^z2-([0-9a-f]{6})-([0-9a-f]{6})-([0-9a-f]{6})-([01])-([0-9a-z]{6})-([0-9a-z]{${KEPT_POINTS * 4}})-([0-9a-z]{${KEPT_WIDTHS * 2}})$`);
const digits = (v: number) => Math.round(Math.min(100, Math.max(0, v)) * 12.95).toString(36).padStart(2, "0");
const numbers = (s: string) => (s.match(/../g) ?? []).map((p) => parseInt(p, 36) / 12.95);

export function encodeLogo({ line, bot, tile, ink, skin, furry }: LogoStyle): string {
  const widths = resample(line.widths.map((w, i): Point => [i, w]), KEPT_WIDTHS).map((p) => digits(p[1])).join("");
  const points = resample(line.points, KEPT_POINTS).map((p) => digits(p[0]) + digits(p[1])).join("");
  const colors = [tile, ink, skin].map((color) => color.replace("#", "")).join("-");
  return `z2-${colors}-${furry ? 1 : 0}-${digits(bot.x)}${digits(bot.y)}${digits(bot.r)}-${points}-${widths}`;
}

/** The part of the text that stands for the line. */
const lineText = (text: string) => text.split("-").slice(-2).join("-");
const presetLines = new Map(PRESET_KEYS.map((key) => [lineText(encodeLogo(LOGO_PRESETS[key])), LOGO_PRESETS[key].line]));

/** null: not a logo, or one of a later version. */
export function decodeLogo(text: string | null | undefined): LogoStyle | null {
  const m = FORM.exec(text ?? "");
  if (!m) return null;
  const [x, y, r] = numbers(m[5]!) as [number, number, number], flat = numbers(m[6]!), kept = numbers(m[7]!);
  if (r < 5 || r > 40) return null;
  const look = { bot: { x, y, r }, tile: `#${m[1]}`, ink: `#${m[2]}`, skin: `#${m[3]}`, furry: m[4] === "1" };
  const preset = presetLines.get(lineText(m[0]));
  if (preset) return { line: preset, ...look };
  const points = resample(Array.from({ length: KEPT_POINTS }, (_, i): Point => [flat[i * 2]!, flat[i * 2 + 1]!]));
  const widths = Array.from({ length: LINE_POINTS }, (_, i) => {
    const at = (i / (LINE_POINTS - 1)) * (KEPT_WIDTHS - 1), k = Math.min(KEPT_WIDTHS - 2, Math.floor(at));
    return Math.min(16, kept[k]! + (kept[k + 1]! - kept[k]!) * (at - k));
  });
  return { line: { points, widths }, ...look };
}

