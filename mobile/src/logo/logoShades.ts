import type { LogoStyle } from "./logoStyle.ts";
import { STANDARD_COLOR, hexToRgb, luminance, mix, rgbToHex } from "./themeColors.ts";

/** The colours a logo is drawn with, worked out from the three its owner picked. */

/** The shades of the standard tile are drawn by hand, as in `theme.css`. */
const STANDARD_TILE = { start: "#f95c37", mid: STANDARD_COLOR, end: "#d52b12", glow: "#ffd9cb", shadow: "#6e1508" };
const WHITE = "#ffffff", BLACK = "#000000";

/** Pale tiles get a lighter gradient and shadow. */
const isPale = (tile: string) => luminance(tile) > 0.43;

function colorDist(a: string, b: string): number {
  const A = hexToRgb(a), B = hexToRgb(b);
  return Math.hypot(A[0] - B[0], A[1] - B[1], A[2] - B[2]) / 441.7;
}

/** Darkens metallic tones while preserving warm chroma (so gold stays warm bronze, silver cools to steel). */
function metalShade(hex: string, amount: number): string {
  const [r, g, b] = hexToRgb(hex);
  const max = Math.max(r, g, b), min = Math.min(r, g, b);
  const sat = max > 0 ? (max - min) / max : 0;
  const target = sat > 0.12 ? rgbToHex([r * 0.24, g * 0.14, b * 0.1]) : "#181d28";
  return mix(hex, target, amount);
}

function tileShades(mid: string, mecha: boolean): typeof STANDARD_TILE {
  if (mid === STANDARD_COLOR) return STANDARD_TILE;
  const pale = isPale(mid), veryDark = luminance(mid) < 0.03;
  return {
    start: mix(mid, WHITE, pale ? 0.35 : mecha && veryDark ? 0.09 : 0.14),
    mid,
    end: mix(mid, BLACK, pale ? 0.06 : mecha && veryDark ? 0.42 : 0.17),
    glow: veryDark ? (mecha ? "#4cc8ff" : "#f8d286") : mix(mid, WHITE, 0.72),
    shadow: mix(mid, BLACK, 0.62),
  };
}

export interface MetalShades {
  hi: string; upper: string; midBand: string; band: string; bounce: string; edge: string;
  bevelHi: string; bevelLo: string;
  inkHi: string; inkMid: string; inkBand: string; inkBounce: string;
}

export interface SlimeShades {
  core: string; mid: string; rim: string; edge: string;
  caustic: string; causticTile: string; stroke: string; inkRim: string;
}

export interface MechaShades {
  shellHi: string; shellMid: string; shellDeep: string; shellRim: string;
  faceHi: string; faceMid: string; faceWarm: string; faceBounce: string;
  arc: string; arcCore: string;
  innerSkin: [string, string, string, string];
  innerEye: string;
}

export interface LogoShades {
  tile: typeof STANDARD_TILE; pale: boolean; dark: boolean;
  /** From the top left to the bottom right of the line. */
  ink: [string, string];
  /** From the lit side of the body to its edge, at 0, 0.5, 0.8 and 1. */
  skin: [string, string, string, string];
  /** Hairs: below the body, in the shade and in the light. */
  under: string; shade: string; light: string; eye: string;
  metal: MetalShades;
  slime: SlimeShades;
  mecha: MechaShades;
}

export function logoShades({ tile: color, ink, skin, material }: LogoStyle): LogoShades {
  // On a dark body the eyes are light.
  const tile = tileShades(color, material === "mecha"), dark = luminance(skin) < 0.18, paleSkin = luminance(skin) > 0.72;
  const darkInk = luminance(ink) < 0.18, veryDarkTile = luminance(color) < 0.04;

  // Iron Man hot-rod candy crimson on dark/pale tiles, sleek titanium on red tiles or Mark-II silver skin.
  let shellBase = "#d6221b";
  if (veryDarkTile && colorDist(skin, "#dde3ec") < 0.18) shellBase = "#3a4252";
  else if (!veryDarkTile && colorDist(color, "#d6221b") < 0.3) shellBase = "#262b36";
  else if (!veryDarkTile && !isPale(color)) shellBase = mix(color, "#101420", 0.25);

  const isCrimson = colorDist(shellBase, "#d6221b") < 0.25;
  const upperMetal = dark ? mix(skin, WHITE, 0.24) : paleSkin ? mix(skin, "#cfd6e2", 0.32) : mix(skin, WHITE, 0.28);
  const bandMetal = metalShade(skin, dark ? 0.82 : paleSkin ? 0.64 : 0.68);

  return {
    tile, pale: isPale(color), dark,
    ink: [mix(ink, WHITE, 0.12), mix(ink, tile.mid, luminance(ink) > 0.9 ? 0.12 : 0.06)],
    skin: [mix(skin, WHITE, dark ? 0.2 : 0.7), skin, mix(skin, tile.shadow, 0.08), mix(skin, tile.mid, 0.2)],
    under: mix(skin, tile.shadow, dark ? 0.4 : 0.18), shade: mix(skin, tile.shadow, dark ? 0.45 : 0.24), light: mix(skin, WHITE, dark ? 0.22 : 0.8),
    eye: dark ? "#fff4d8" : "#17161a",
    metal: {
      hi: mix(skin, WHITE, dark ? 0.56 : 0.86),
      upper: upperMetal,
      midBand: mix(upperMetal, bandMetal, 0.24),
      band: bandMetal,
      bounce: mix(mix(skin, tile.mid, dark ? 0.52 : 0.42), WHITE, dark ? 0.34 : 0.44),
      edge: metalShade(skin, dark ? 0.58 : 0.42),
      bevelHi: mix(skin, WHITE, 0.88),
      bevelLo: metalShade(skin, 0.75),
      inkHi: mix(ink, WHITE, darkInk ? 0.52 : 0.85),
      inkMid: darkInk ? mix(ink, "#6a7284", 0.32) : mix(ink, "#b9c2d1", 0.34),
      inkBand: metalShade(ink, darkInk ? 0.82 : 0.56),
      inkBounce: mix(ink, tile.glow, 0.55),
    },
    slime: {
      core: mix(skin, WHITE, dark ? 0.26 : 0.58),
      mid: skin,
      rim: dark ? mix(skin, tile.mid, 0.32) : mix(skin, tile.mid, paleSkin ? 0.24 : 0.14),
      edge: mix(skin, tile.shadow, dark ? 0.48 : 0.24),
      caustic: dark ? mix(tile.glow, skin, 0.35) : mix(skin, WHITE, 0.62),
      causticTile: mix(skin, tile.glow, 0.42),
      stroke: mix(skin, WHITE, dark ? 0.35 : 0.68),
      inkRim: mix(ink, tile.mid, 0.28),
    },
    mecha: {
      shellHi: isCrimson ? "#ff6859" : mix(shellBase, WHITE, 0.56),
      shellMid: shellBase,
      shellDeep: isCrimson ? "#7a0c0a" : metalShade(shellBase, 0.72),
      shellRim: isCrimson ? "#ff8b75" : mix(shellBase, WHITE, 0.62),
      faceHi: mix(skin, WHITE, dark ? 0.52 : 0.76),
      faceMid: skin,
      faceWarm: dark ? mix(skin, "#12151e", 0.62) : metalShade(skin, 0.46),
      faceBounce: mix(skin, WHITE, 0.42),
      arc: "#5ce6ff",
      arcCore: "#f2feff",
      innerSkin: ["#ffffff", "#fffbf2", "#ede3d4", "#dfd2c0"],
      innerEye: "#17161a",
    },
  };
}
