/** The theme colours that follow from one colour, the background of the owner's Zeno.
 * The phone keeps the same file (`mobile/src/logic/themeColors.ts`); its test fails when the two differ. */

/** The standard colour. Its shades are drawn by hand in `theme.css`; those of every other colour are worked out here. */
export const STANDARD_COLOR = "#ef4023";

export type Rgb = [r: number, g: number, b: number];
export const hexToRgb = (hex: string): Rgb => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16)) as Rgb;
export const rgbToHex = (rgb: Rgb): string => `#${rgb.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("")}`;

const toLinear = (v: number) => (v <= 10 ? v / 3295 : ((v / 255 + 0.055) / 1.055) ** 2.4);
const fromLinear = (v: number) => 255 * (v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055);

/** How bright a colour looks, 0 (black) to 1 (white). */
export function luminance(hex: string): number {
  const [r, g, b] = hexToRgb(hex).map(toLinear) as Rgb;
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
/** WCAG contrast, 1 to 21. */
export function contrast(a: string, b: string): number {
  const [x, y] = [luminance(a) + 0.05, luminance(b) + 0.05];
  return Math.max(x, y) / Math.min(x, y);
}

/** OKLCH: equal steps of lightness (0..1) look equal in every hue. */
type Lch = [lightness: number, chroma: number, hue: number];
function hexToLch(hex: string): Lch {
  const [r, g, b] = hexToRgb(hex).map(toLinear) as Rgb;
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  const x = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s, y = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, Math.hypot(x, y), Math.atan2(y, x)];
}
/** A colour the screen cannot show loses chroma, never its lightness or hue. */
function lchToHex([lightness, chroma, hue]: Lch): string {
  for (let c = chroma; ; c = c < 0.004 ? 0 : c * 0.96) {
    const x = c * Math.cos(hue), y = c * Math.sin(hue);
    const l = (lightness + 0.3963377774 * x + 0.2158037573 * y) ** 3;
    const m = (lightness - 0.1055613458 * x - 0.0638541728 * y) ** 3;
    const s = (lightness - 0.0894841775 * x - 1.291485548 * y) ** 3;
    const rgb = [
      4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
      -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
      -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ];
    if (c === 0 || rgb.every((v) => v > -0.0005 && v < 1.0005)) return rgbToHex(rgb.map((v) => fromLinear(Math.min(1, Math.max(0, v)))) as Rgb);
  }
}

const mix = (a: string, b: string, share: number): string => {
  const other = hexToRgb(b);
  return rgbToHex(hexToRgb(a).map((v, i) => v + (other[i as 0 | 1 | 2] - v) * share) as Rgb);
};
const clear = (hex: string, alpha: number) => `rgb(${hexToRgb(hex).join(" ")} / ${alpha})`;
const WHITE = "#ffffff", BLACK = "#000000";

/** The colour itself, or as much darker as white needs to stand out on it. On the way a pale colour gets stronger, or it
 * would turn grey, and yellow moves towards amber, or it would turn olive. */
function darkFor([l, c, h]: Lch, wanted: number): Lch {
  const degrees = (h * 180) / Math.PI, amber = (Math.max(0, 28 - Math.abs(degrees - 92) * 0.8) * Math.PI) / 180;
  for (let at = l; ; at -= 0.01) {
    const color: Lch = at === l ? [l, c, h] : [at, c * (l / at) ** 1.5, h - amber * Math.min(1, (l - at) / 0.2)];
    if (contrast(lchToHex(color), WHITE) >= wanted) return color;
  }
}

/** Named like the variables in `theme.css`, without the dashes in front. */
export type ThemeColors = Record<
  | "brand" | "brand-hover" | "brand-active" | "brand-ink" | "on-brand" | "brand-tint" | "brand-tint-hover"
  | "brand-border" | "brand-ring" | "brand-ring-subtle" | "brand-glow" | "shadow-brand-btn", string>;

const soft = (brand: string) => ({
  "brand-glow": `radial-gradient(circle, ${clear(brand, 0.17)} 0%, ${clear(brand, 0)} 72%)`,
  "shadow-brand-btn": `0 1px 2px ${clear(brand, 0.28)}, inset 0 1px 0 rgb(255 255 255 / 0.18)`,
});

function lightTheme(color: Lch): ThemeColors {
  // White on the standard colour has a contrast of 3.8.
  const base = darkFor(color, 3.8), [l, c, h] = base, brand = lchToHex(base);
  // On a nearly black button only lighter shows.
  const [hover, active] = l < 0.35 ? [0.08, -0.05] : [-0.045, -0.09];
  return {
    brand, "brand-hover": lchToHex([l + hover, c, h]), "brand-active": lchToHex([Math.max(0, l + active), c, h]),
    "brand-ink": lchToHex(darkFor(base, 5.2)), "on-brand": WHITE,
    "brand-tint": mix(brand, WHITE, 0.935), "brand-tint-hover": mix(brand, WHITE, 0.88), "brand-border": mix(brand, WHITE, 0.77),
    "brand-ring": clear(brand, 0.22), "brand-ring-subtle": clear(brand, 0.14), ...soft(brand),
  };
}

function darkTheme([l, c, h]: Lch): ThemeColors {
  // On dark surfaces a dark colour becomes lighter; black, greys and paper become nearly white.
  const vivid = Math.min(1, Math.max(0, (c - 0.02) / 0.05)), at = Math.max(l, 0.93 - 0.31 * vivid);
  const brand = lchToHex([at, c, h]);
  return {
    brand, "brand-hover": lchToHex([Math.min(0.98, at + 0.05), c, h]), "brand-active": lchToHex([at - 0.06, c, h]),
    "brand-ink": lchToHex([Math.max(at, 0.76), c, h]), "on-brand": contrast(brand, WHITE) >= 3.4 ? WHITE : lchToHex([0.23, Math.min(c, 0.05), h]),
    "brand-tint": clear(brand, 0.15), "brand-tint-hover": clear(brand, 0.23), "brand-border": clear(brand, 0.34),
    "brand-ring": clear(brand, 0.32), "brand-ring-subtle": clear(brand, 0.2), ...soft(brand),
  };
}

/** Coloured surfaces with white on them, the same in both themes. */
export type LogoColors = Record<"logo-bg-start" | "logo-bg-mid" | "logo-bg-end" | "logo-glow-start" | "logo-glow-mid" | "logo-crescent-start" | "logo-crescent-mid" | "logo-crescent-end" | "logo-shadow", string>;
const logoColors = (mid: string): LogoColors => ({
  "logo-bg-start": mix(mid, WHITE, 0.14), "logo-bg-mid": mid, "logo-bg-end": mix(mid, BLACK, 0.17),
  "logo-glow-start": mix(mid, WHITE, 0.76), "logo-glow-mid": mix(mid, WHITE, 0.42),
  "logo-crescent-start": mix(mid, WHITE, 0.87), "logo-crescent-mid": WHITE, "logo-crescent-end": mix(mid, WHITE, 0.8),
  "logo-shadow": mix(mid, BLACK, 0.62),
});

export function themeColors(hex: string): { light: ThemeColors; dark: ThemeColors; logo: LogoColors } {
  const color = hexToLch(hex), light = lightTheme(color);
  return { light, dark: darkTheme(color), logo: logoColors(light.brand) };
}
