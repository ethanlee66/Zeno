import { hexToRgb, luminance, rgbToHex, type Rgb } from "../logo/themeColors";

/** Colours as `#rrggbb`, and the numbers a palette needs. */
export { hexToRgb, luminance, rgbToHex, type Rgb };
/** Hue 0..360, saturation and brightness 0..1. */
export type Hsv = [h: number, s: number, v: number];

/** Lower case and with `#`, or null when it is not six hex digits. */
export function readHex(text: string): string | null {
  const m = /^#?([0-9a-f]{6})$/i.exec(text.trim());
  return m ? `#${m[1]!.toLowerCase()}` : null;
}

export function rgbToHsv([r, g, b]: Rgb): Hsv {
  const max = Math.max(r, g, b), span = max - Math.min(r, g, b);
  if (!span) return [0, 0, max / 255];
  let sixth = (r - g) / span + 4;
  if (max === r) sixth = ((g - b) / span + 6) % 6;
  else if (max === g) sixth = (b - r) / span + 2;
  return [sixth * 60, span / max, max / 255];
}

export function hsvToRgb([h, s, v]: Hsv): Rgb {
  const channel = (n: number) => {
    const k = (n + h / 60) % 6;
    return 255 * (v - v * s * Math.max(0, Math.min(k, 4 - k, 1)));
  };
  return [channel(5), channel(3), channel(1)];
}
