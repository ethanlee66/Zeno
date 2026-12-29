import { STANDARD_COLOR, themeColors, type LogoColors, type ThemeColors } from "./themeColors.ts";

/** The background colour of the owner's Zeno, `#rrggbb` in lower case; every theme colour follows from it. */
export type Accent = string;
export const isAccent = (v: unknown): v is Accent => typeof v === "string" && /^#[0-9a-f]{6}$/.test(v);

/** The console's colours, value for value from `web/src/theme.css`; `tokens.test.ts` fails when the two drift apart. */
export const NEUTRAL = {
  light: {
    shell: "#f2f2f5",
    card: "#ffffff",
    pill: "#f3f3f6",
    line: "#e4e4ea",
    strong: "#d4d4dc",
    ink: "#17171a",
    inkSoft: "#52525b",
    inkMuted: "#71717a",
    live: "#16a34a",
    danger: "#dc2626",
    dangerTint: "rgba(220, 38, 38, 0.1)",
    ai: "#5b46d6",
  },
  dark: {
    shell: "#0f1014",
    card: "#1c1e26",
    pill: "#252832",
    line: "#323644",
    strong: "#454a5c",
    ink: "#f2f3f7",
    inkSoft: "#c1c5d4",
    inkMuted: "#989db0",
    live: "#4ade80",
    danger: "#fb7185",
    dangerTint: "rgba(244, 63, 94, 0.14)",
    ai: "#b9aaff",
  },
} as const;
/** Drawn by hand for `STANDARD_COLOR`; `accentTokens` works out those of every other colour. */
export const BRAND = {
  light: {
    brand: "#ef4023",
    brandPressed: "#c82b12",
    brandInk: "#c93219",
    onBrand: "#ffffff",
    brandTint: "#fff3f0",
    brandBorder: "#fdd4ca",
    brandRing: "rgba(239, 64, 35, 0.22)",
  },
  dark: {
    brand: "#f25134",
    brandPressed: "#de4024",
    brandInk: "#ff856c",
    onBrand: "#ffffff",
    brandTint: "rgba(242, 81, 52, 0.15)",
    brandBorder: "rgba(242, 81, 52, 0.34)",
    brandRing: "rgba(242, 81, 52, 0.32)",
  },
} as const;
/** The mark looks the same in both schemes. */
export const LOGO = {
  bg0: "#f95c37",
  bg1: "#ef4023",
  bg2: "#d52b12",
  glow0: "#ffd9cb",
  glow1: "#ff8c69",
  moon0: "#ffe6dc",
  moon1: "#ffffff",
  moon2: "#ffd5c5",
  shadow: "#6e1508",
} as const;

type Brand = Record<keyof typeof BRAND.light, string>;
type Logo = Record<keyof typeof LOGO, string>;

/** React Native does not read `rgb(1 2 3 / 0.4)`. */
const native = (v: string) => v.replace(/^rgb\((\d+) (\d+) (\d+) \/ ([\d.]+)\)$/, "rgba($1, $2, $3, $4)");
const brandOf = (t: ThemeColors): Brand => ({
  brand: t.brand,
  brandPressed: t["brand-active"],
  brandInk: t["brand-ink"],
  onBrand: t["on-brand"],
  brandTint: native(t["brand-tint"]),
  brandBorder: native(t["brand-border"]),
  brandRing: native(t["brand-ring"]),
});
const logoOf = (t: LogoColors): Logo => ({
  bg0: t["logo-bg-start"],
  bg1: t["logo-bg-mid"],
  bg2: t["logo-bg-end"],
  glow0: t["logo-glow-start"],
  glow1: t["logo-glow-mid"],
  moon0: t["logo-crescent-start"],
  moon1: t["logo-crescent-mid"],
  moon2: t["logo-crescent-end"],
  shadow: t["logo-shadow"],
});

export function accentTokens(accent: Accent): { light: Brand; dark: Brand; logo: Logo } {
  if (accent === STANDARD_COLOR) return { ...BRAND, logo: LOGO };
  const { light, dark, logo } = themeColors(accent);
  return { light: brandOf(light), dark: brandOf(dark), logo: logoOf(logo) };
}
