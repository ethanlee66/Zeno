import { createContext, useContext } from "react";
import { useColorScheme } from "react-native";
import { STANDARD_COLOR } from "./logic/themeColors.ts";
import { accentTokens, NEUTRAL, type Accent } from "./logic/tokens.ts";

/** `float`: what floats over a page. Not blurred: the page behind it scrolls, so the blur would be redone every frame. `well`: a quiet surface inside a card or sheet. `done`: behind a finished to-do. `held`: a white surface under the finger. */
const EXTRA = {
  light: {
    amber: "#92400e",
    amberTint: "#fffbeb",
    amberDot: "#d97706",
    cardShadow: "0px 6px 20px rgba(24, 24, 40, 0.045), 0px 1px 2px rgba(24, 24, 40, 0.04)",
    floatShadow: "0px 12px 36px rgba(24, 24, 40, 0.16), 0px 2px 6px rgba(24, 24, 40, 0.06)",
    float: "rgba(255, 255, 255, 0.96)",
    floatLine: "rgba(255, 255, 255, 1)",
    sheet: "#fafafc",
    scrim: "rgba(12, 12, 18, 0.34)",
    dim: "rgba(12, 12, 18, 0.14)",
    well: "rgba(24, 24, 40, 0.055)",
    done: "#16a34a",
    held: "#e6e6ec",
  },
  dark: {
    amber: "#fcd34d",
    amberTint: "#292012",
    amberDot: "#fbbf24",
    cardShadow: "0px 0px 0px 0.5px rgba(255, 255, 255, 0.07)",
    floatShadow: "0px 14px 40px rgba(0, 0, 0, 0.55), 0px 0px 0px 0.5px rgba(255, 255, 255, 0.1)",
    float: "rgba(30, 32, 41, 0.96)",
    floatLine: "rgba(255, 255, 255, 0.12)",
    sheet: "#16181f",
    scrim: "rgba(0, 0, 0, 0.56)",
    dim: "rgba(0, 0, 0, 0.42)",
    well: "rgba(255, 255, 255, 0.075)",
    done: "#22a55b",
    held: "#2d303c",
  },
} as const;

export const AccentContext = createContext<Accent>(STANDARD_COLOR);
export const LocaleContext = createContext<string>("");
const build = (scheme: "light" | "dark", accent: Accent, locale: string) => {
  const own = accentTokens(accent);
  return { ...NEUTRAL[scheme], ...own[scheme], ...EXTRA[scheme], logo: own.logo, locale };
};
export type Theme = ReturnType<typeof build>;
const built = new Map<string, Theme>();
/** Light or dark follows the phone, the accent and language follow the console. */
export function useTheme(): Theme {
  const scheme = useColorScheme() === "dark" ? "dark" : "light";
  const accent = useContext(AccentContext);
  const locale = useContext(LocaleContext);
  const key = `${scheme}/${accent}/${locale}`;
  let theme = built.get(key);
  if (!theme) built.set(key, (theme = build(scheme, accent, locale)));
  return theme;
}
