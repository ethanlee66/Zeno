import type { LogoStyle } from "./logoStyle.ts";
import { STANDARD_COLOR, luminance, mix } from "./themeColors.ts";

/** The colours a logo is drawn with, worked out from the three its owner picked. */

/** The shades of the standard tile are drawn by hand, as in `theme.css`. */
const STANDARD_TILE = { start: "#f95c37", mid: STANDARD_COLOR, end: "#d52b12", glow: "#ffd9cb", shadow: "#6e1508" };
const WHITE = "#ffffff", BLACK = "#000000";

/** Pale tiles get a lighter gradient and shadow. */
const isPale = (tile: string) => luminance(tile) > 0.43;

function tileShades(mid: string): typeof STANDARD_TILE {
  if (mid === STANDARD_COLOR) return STANDARD_TILE;
  const pale = isPale(mid);
  return { start: mix(mid, WHITE, pale ? 0.35 : 0.14), mid, end: mix(mid, BLACK, pale ? 0.06 : 0.17), glow: luminance(mid) < 0.03 ? "#f8d286" : mix(mid, WHITE, 0.72), shadow: mix(mid, BLACK, 0.62) };
}

export interface LogoShades {
  tile: typeof STANDARD_TILE; pale: boolean;
  /** From the top left to the bottom right of the line. */
  ink: [string, string];
  /** From the lit side of the body to its edge, at 0, 0.5, 0.8 and 1. */
  skin: [string, string, string, string];
  /** Hairs: below the body, in the shade and in the light. */
  under: string; shade: string; light: string; eye: string;
}

export function logoShades({ tile: color, ink, skin }: LogoStyle): LogoShades {
  // On a dark body the eyes are light.
  const tile = tileShades(color), dark = luminance(skin) < 0.18;
  return {
    tile, pale: isPale(color),
    ink: [mix(ink, WHITE, 0.12), mix(ink, tile.mid, luminance(ink) > 0.9 ? 0.12 : 0.06)],
    skin: [mix(skin, WHITE, dark ? 0.2 : 0.7), skin, mix(skin, tile.shadow, 0.08), mix(skin, tile.mid, 0.2)],
    under: mix(skin, tile.shadow, dark ? 0.4 : 0.18), shade: mix(skin, tile.shadow, dark ? 0.45 : 0.24), light: mix(skin, WHITE, dark ? 0.22 : 0.8),
    eye: dark ? "#fff4d8" : "#17161a",
  };
}
