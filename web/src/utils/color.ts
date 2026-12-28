/** Colours as `#rrggbb`, and the numbers a palette needs. */

export type Rgb = [r: number, g: number, b: number];
/** Hue 0..360, saturation and brightness 0..1. */
export type Hsv = [h: number, s: number, v: number];

/** Lower case and with `#`, or null when it is not six hex digits. */
export function readHex(text: string): string | null {
  const m = /^#?([0-9a-f]{6})$/i.exec(text.trim());
  return m ? `#${m[1]!.toLowerCase()}` : null;
}

export const hexToRgb = (hex: string): Rgb => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16)) as Rgb;
export const rgbToHex = (rgb: Rgb): string => `#${rgb.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("")}`;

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

/** How bright a colour looks, 0 (black) to 1 (white). */
export function luminance(hex: string): number {
  const [r, g, b] = hexToRgb(hex).map((v) => (v <= 10 ? v / 3295 : ((v / 255 + 0.055) / 1.055) ** 2.4)) as Rgb;
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
