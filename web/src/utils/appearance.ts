import { useCallback, useEffect, useState } from "react";

export type ThemeMode = "light" | "dark" | "system";
export type AccentColor = "vermilion" | "charcoal" | "emerald" | "cobalt";
export type ListDensity = "comfortable" | "compact";

export interface AppearancePrefs {
  theme: ThemeMode;
  accent: AccentColor;
  density: ListDensity;
}

const KEY_THEME = "zeno.pref.theme";
const KEY_ACCENT = "zeno.pref.accent";
const KEY_DENSITY = "zeno.pref.density";

export const ACCENT_ORDER: AccentColor[] = ["vermilion", "charcoal", "emerald", "cobalt"];

const VALID_THEMES = new Set<ThemeMode>(["light", "dark", "system"]);
const VALID_ACCENTS = new Set<AccentColor>(ACCENT_ORDER);
const VALID_DENSITIES = new Set<ListDensity>(["comfortable", "compact"]);

function readStorage<T extends string>(key: string, valid: Set<T>, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    if (raw && valid.has(raw as T)) return raw as T;
  } catch { /* ignore */ }
  return fallback;
}

export function readAppearancePrefs(): AppearancePrefs {
  return {
    theme: readStorage(KEY_THEME, VALID_THEMES, "light"),
    accent: readStorage(KEY_ACCENT, VALID_ACCENTS, "vermilion"),
    density: readStorage(KEY_DENSITY, VALID_DENSITIES, "comfortable"),
  };
}

function resolveTheme(mode: ThemeMode): "light" | "dark" {
  if (mode === "light" || mode === "dark") return mode;
  if (typeof window !== "undefined" && window.matchMedia?.("(prefers-color-scheme: dark)").matches) return "dark";
  return "light";
}

function applyResolvedTheme(resolved: "light" | "dark", prefs: AppearancePrefs): void {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  root.dataset.theme = resolved;
  root.dataset.accent = prefs.accent;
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
}

type Listener = (next: AppearancePrefs) => void;
const listeners = new Set<Listener>();
let currentPrefs: AppearancePrefs = readAppearancePrefs();

function broadcast(next: AppearancePrefs) {
  currentPrefs = next;
  applyAppearancePrefs(next);
  try {
    localStorage.setItem(KEY_THEME, next.theme);
    localStorage.setItem(KEY_ACCENT, next.accent);
    localStorage.setItem(KEY_DENSITY, next.density);
  } catch { /* ignore */ }
  for (const fn of listeners) fn(next);
}

/** Call once before React renders so initial paint matches persisted theme, accent, and density. */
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

export function useAppearance() {
  const [prefs, setPrefs] = useState<AppearancePrefs>(() => currentPrefs);

  useEffect(() => {
    const onChange: Listener = (next) => setPrefs(next);
    listeners.add(onChange);
    return () => { listeners.delete(onChange); };
  }, []);

  const setTheme = useCallback((theme: ThemeMode) => broadcast({ ...currentPrefs, theme }), []);
  const setAccent = useCallback((accent: AccentColor) => broadcast({ ...currentPrefs, accent }), []);
  const setDensity = useCallback((density: ListDensity) => broadcast({ ...currentPrefs, density }), []);

  return { ...prefs, setTheme, setAccent, setDensity };
}
