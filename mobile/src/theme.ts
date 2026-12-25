import { createContext, useContext } from "react";
import { useColorScheme } from "react-native";
import { BRAND, LOGO, NEUTRAL, type Accent } from "./logic/tokens.ts";

const EXTRA = {
  light: {
    amber: "#92400e",
    amberTint: "#fffbeb",
    amberDot: "#d97706",
    cardShadow: "0px 1px 2px rgba(15, 15, 20, 0.03), 0px 0px 0px 1px rgba(15, 15, 20, 0.05)",
  },
  dark: {
    amber: "#fcd34d",
    amberTint: "#292012",
    amberDot: "#fbbf24",
    cardShadow: "0px 1px 2px rgba(0, 0, 0, 0.24), 0px 0px 0px 1px rgba(255, 255, 255, 0.06)",
  },
} as const;

export const AccentContext = createContext<Accent>("vermilion");
const build = (scheme: "light" | "dark", accent: Accent) => ({
  ...NEUTRAL[scheme],
  ...BRAND[scheme][accent],
  ...EXTRA[scheme],
  logo: LOGO[accent],
});
export type Theme = ReturnType<typeof build>;
const built = new Map<string, Theme>();
/** Light or dark follows the phone, the accent follows the console. */
export function useTheme(): Theme {
  const scheme = useColorScheme() === "dark" ? "dark" : "light";
  const accent = useContext(AccentContext);
  const key = `${scheme}/${accent}`;
  let theme = built.get(key);
  if (!theme) built.set(key, (theme = build(scheme, accent)));
  return theme;
}
