import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { DEFAULT_LOGO, TILE_COLORS, decodeLogo, encodeLogo, presetOf, type LogoStyle } from "../logo/logoStyle";
import { STANDARD_COLOR, themeColors } from "../logo/themeColors";
import { shareLogoImage } from "./logoImage";

export type ThemeMode = "light" | "dark" | "system";
export type ListDensity = "comfortable" | "compact";

export interface AppearancePrefs {
  theme: ThemeMode;
  density: ListDensity;
  /** The background of the logo is the theme colour of the console. */
  logo: LogoStyle;
}

const KEY_THEME = "zeno.pref.theme";
const KEY_DENSITY = "zeno.pref.density";
const KEY_LOGO = "zeno.pref.logo";
const KEY_OWN_LOGO = "zeno.pref.ownLogo";
/** `index.html` and the pages of the other windows put it in place before they start. */
const KEY_THEME_CSS = "zeno.pref.themeCss";

const VALID_THEMES = new Set<ThemeMode>(["light", "dark", "system"]);
const VALID_DENSITIES = new Set<ListDensity>(["comfortable", "compact"]);

function readStorage<T extends string>(key: string, valid: Set<T>, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    if (raw && valid.has(raw as T)) return raw as T;
  } catch { /* ignore */ }
  return fallback;
}

/** Until 0.11 the accent was a choice of its own, and a logo could follow it: its colour goes into the logo, once. */
function mergeAccent(): void {
  const KEY_ACCENT = "zeno.pref.accent";
  try {
    const accent = localStorage.getItem(KEY_ACCENT);
    if (accent === null) return;
    const tiles: Record<string, string> = { charcoal: TILE_COLORS.ink, emerald: TILE_COLORS.emerald, cobalt: TILE_COLORS.cobalt };
    const tile = tiles[accent] ?? STANDARD_COLOR, logo = localStorage.getItem(KEY_LOGO);
    if (!logo) localStorage.setItem(KEY_LOGO, encodeLogo({ ...DEFAULT_LOGO, tile }));
    else if (logo.startsWith("z2-accent-")) localStorage.setItem(KEY_LOGO, logo.replace("accent", tile.slice(1)));
    localStorage.removeItem(KEY_ACCENT);
  } catch { /* ignore */ }
}

// Read again only when the text changed: logos compare the style to tell whether to draw a new one.
let logoText: string | null = null, logoRead: LogoStyle = DEFAULT_LOGO;
function readLogo(): LogoStyle {
  let text: string | null = null;
  try { text = localStorage.getItem(KEY_LOGO); } catch { /* ignore */ }
  if (text !== logoText) { logoText = text; logoRead = decodeLogo(text) ?? DEFAULT_LOGO; }
  return logoRead;
}

/** The last look that was none of the ready-made ones, to come back to; null: there was none. */
export function readOwnLogo(): LogoStyle | null {
  if (!presetOf(currentPrefs.logo)) return currentPrefs.logo;
  try { return decodeLogo(localStorage.getItem(KEY_OWN_LOGO)); } catch { return null; }
}

export function readAppearancePrefs(): AppearancePrefs {
  mergeAccent();
  return {
    theme: readStorage(KEY_THEME, VALID_THEMES, "light"),
    density: readStorage(KEY_DENSITY, VALID_DENSITIES, "comfortable"),
    logo: readLogo(),
  };
}

function resolveTheme(mode: ThemeMode): "light" | "dark" {
  if (mode === "light" || mode === "dark") return mode;
  if (typeof window !== "undefined" && window.matchMedia?.("(prefers-color-scheme: dark)").matches) return "dark";
  return "light";
}

/** What a theme colour changes in `theme.css`; nothing for the standard one. */
export function themeCss(color: string): string {
  if (color === STANDARD_COLOR) return "";
  const { light, dark, logo } = themeColors(color);
  const rule = (selector: string, values: Record<string, string>) => `${selector}{${Object.entries(values).map(([name, value]) => `--${name}:${value}`).join(";")}}`;
  // `:root` twice: stronger than `theme.css`, whichever comes first.
  return rule(":root:root", { ...light, ...logo }) + rule(':root:root[data-theme="dark"]', dark);
}

function applyThemeColor(color: string): void {
  const root = document.documentElement;
  if (root.dataset.accent === color) return;
  const css = themeCss(color);
  let own = document.getElementById("zeno-theme");
  if (!own) {
    own = document.createElement("style");
    own.id = "zeno-theme";
    document.head.append(own);
  }
  own.textContent = css;
  try { localStorage.setItem(KEY_THEME_CSS, css); } catch { /* the next start then begins in the standard colour */ }
  // Last: pages agents show read the colours anew when it changes.
  root.dataset.accent = color;
}

function applyResolvedTheme(resolved: "light" | "dark", prefs: AppearancePrefs): void {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  root.dataset.theme = resolved;
  applyThemeColor(prefs.logo.tile);
  root.dataset.density = prefs.density;
  root.style.colorScheme = resolved;
}

let lastSyncedDesktopTheme: ThemeMode | null = null;

function syncDesktopTheme(mode: ThemeMode): void {
  if (typeof window === "undefined") return;
  const setDesktopTheme = window.zenoDesktop?.setTheme;
  if (!setDesktopTheme || lastSyncedDesktopTheme === mode) return;
  lastSyncedDesktopTheme = mode;
  void setDesktopTheme(mode)
    .then((res) => {
      if (res?.ok && currentPrefs.theme === "system") {
        applyResolvedTheme(res.isDark ? "dark" : "light", currentPrefs);
      }
    })
    .catch(() => {
      if (lastSyncedDesktopTheme === mode) lastSyncedDesktopTheme = null;
    });
}

export function applyAppearancePrefs(prefs: AppearancePrefs): void {
  applyResolvedTheme(resolveTheme(prefs.theme), prefs);
  syncDesktopTheme(prefs.theme);
  shareLogoImage(prefs.logo);
}

const ENDPOINT = "/api/settings/appearance";
/** Paired phones follow the logo and its theme colour; each browser keeps its own copy, so a failure here changes nothing on screen. */
function shareLogo(logo: string): void {
  void fetch(ENDPOINT, { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ logo }) }).catch(() => {});
}
/** Tells the backend about a logo picked before it kept one. */
export async function shareFirstLogo(): Promise<void> {
  try {
    const res = await fetch(ENDPOINT);
    const saved = res.ok ? ((await res.json()) as { logo?: unknown }) : null;
    if (saved?.logo === null) shareLogo(logoText ?? encodeLogo(currentPrefs.logo));
  } catch { /* backend not reachable: asked again at the next start */ }
}

type Listener = (next: AppearancePrefs) => void;
const listeners = new Set<Listener>();
let currentPrefs: AppearancePrefs = readAppearancePrefs();

function broadcast(next: AppearancePrefs) {
  const newLogo = next.logo !== currentPrefs.logo, left = !presetOf(currentPrefs.logo) && presetOf(next.logo) ? logoText : null;
  currentPrefs = next;
  applyAppearancePrefs(next);
  try {
    localStorage.setItem(KEY_THEME, next.theme);
    localStorage.setItem(KEY_DENSITY, next.density);
    if (newLogo) {
      logoRead = next.logo;
      localStorage.setItem(KEY_LOGO, logoText = encodeLogo(next.logo));
      if (left) localStorage.setItem(KEY_OWN_LOGO, left);
    }
  } catch { /* ignore */ }
  for (const fn of listeners) fn(next);
}

/** Call once before React renders so initial paint matches persisted theme, theme colour, and density. */
export function initAppearance(): void {
  currentPrefs = readAppearancePrefs();
  applyAppearancePrefs(currentPrefs);
  if (typeof window !== "undefined" && window.matchMedia) {
    const mql = window.matchMedia("(prefers-color-scheme: dark)");
    mql.addEventListener("change", () => {
      if (currentPrefs.theme === "system") applyAppearancePrefs(currentPrefs);
    });
  }
}

/** Takes over what was chosen in another window. */
export function rereadAppearance(): void {
  currentPrefs = readAppearancePrefs();
  applyAppearancePrefs(currentPrefs);
  for (const fn of listeners) fn(currentPrefs);
}

const subscribe = (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn); }; };
/** The theme may also change with the system, without a new choice. */
function subscribeTheme(notify: () => void): () => void {
  const observer = new MutationObserver(notify);
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  return () => observer.disconnect();
}
/** Dark mode, for what is drawn and not styled. */
export const useIsNight = (): boolean => useSyncExternalStore(subscribeTheme, () => document.documentElement.dataset.theme === "dark", () => false);
/** The look of Zeno the owner chose. */
export const useLogoStyle = (): LogoStyle => useSyncExternalStore(subscribe, () => currentPrefs.logo);

export function useAppearance() {
  const [prefs, setPrefs] = useState<AppearancePrefs>(() => currentPrefs);

  useEffect(() => {
    const onChange: Listener = (next) => setPrefs(next);
    listeners.add(onChange);
    return () => { listeners.delete(onChange); };
  }, []);

  const setTheme = useCallback((theme: ThemeMode) => broadcast({ ...currentPrefs, theme }), []);
  const setDensity = useCallback((density: ListDensity) => broadcast({ ...currentPrefs, density }), []);

  const setLogo = useCallback((logo: LogoStyle) => {
    broadcast({ ...currentPrefs, logo });
    shareLogo(encodeLogo(logo));
  }, []);

  return { ...prefs, setTheme, setDensity, setLogo };
}
